//! Compliant end-stops and end-of-stroke dampers on joint values ([`StopLaw`], the force element
//! [`crate::Force::EndStop`]), and the record of what each impact did ([`Impact`]), on them and on
//! the rigid stops of [`crate::Model::stops`]. The forces are in `system/endstops.rs`, the events
//! in `integrate/events.rs`.
//!
//! An end-stop element guards one end of a joint value. Its *excess* `g = sign·(value − position)`
//! is the distance past its position (`sign` is +1 for the upper end, −1 for the lower one), `ġ`
//! its rate:
//!
//! * a **compliant** stop is a one-sided spring-damper, pushing back by `max(0, k·g + c·ġ)`;
//! * a **damper** is a force element that starts at its position and is compressed by `g`: it
//!   resists compression by a force of the compression rate (`c·ġ`, `c·ġ²`) or of the compression
//!   (a table), only while compressing, and its return spring pushes back by `k·g + preload`.
//!   Past its stroke the rigid stop behind it (a [`crate::Stop`]) takes over.
//!
//! A rigid stop ([`crate::Stop`]) is a hard stop with no bounce: the value that reaches it loses
//! the rate toward it, and with it the kinetic energy `½·m·v²` of the inertia `m` the stop meets.
//!
//! Units are the solver's (rad or mm; forces in mN or mN·mm; see the crate docs).

use serde::Deserialize;

use crate::model::{MAX_MAGNITUDE, MAX_PROFILE_POINTS};

/// Impacts a run records at most; past that, the energy still counts in [`crate::Trajectory::stop_energy`]
/// (end-stop elements) and in the energy dissipated.
pub const MAX_IMPACTS: usize = 100_000;

/// Which end of a joint value's range a stop guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bound {
    /// The lower end: the stop is passed by a value going down.
    Min,
    /// The upper end: the stop is passed by a value going up.
    Max,
}

impl Bound {
    /// +1 for the upper end, −1 for the lower one: `sign·(value − position)` grows past the stop.
    pub fn sign(self) -> f64 {
        match self {
            Bound::Max => 1.0,
            Bound::Min => -1.0,
        }
    }
}

/// How a damper's force follows the compression `x` (rad or mm from where it starts) and its rate
/// `ẋ`, while it is being compressed (`ẋ > 0`). Forces in mN (mN·mm on an angle).
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DamperForce {
    /// `c·ẋ`.
    Linear { c: f64 },
    /// `c·ẋ²`.
    Quadratic { c: f64 },
    /// (compression, force) points, compressions increasing: linear in between, held before the
    /// first and after the last. A force that only switches on with the rate is dry friction: under
    /// a push that holds the compression it chatters and drifts. So the force is multiplied by
    /// `min(ẋ / smoothing_speed, 1)`: it is full above `smoothing_speed` (rad/s or mm/s) and falls
    /// to nothing at rest. 0 switches it on at any rate. For explicit steps of `h` the stable
    /// choice is at least `F_max·h / (2·m_eff)`.
    Table {
        points: Vec<(f64, f64)>,
        #[serde(default, skip_serializing_if = "is_zero")]
        smoothing_speed: f64,
    },
}

impl DamperForce {
    /// The force resisting compression `x` at rate `rate` (0 unless compressing).
    pub fn force(&self, x: f64, rate: f64) -> f64 {
        if !(rate > 0.0) {
            return 0.0;
        }
        match self {
            DamperForce::Linear { c } => c * rate,
            DamperForce::Quadratic { c } => c * rate * rate,
            DamperForce::Table { points, smoothing_speed } => {
                let ramp = if *smoothing_speed > 0.0 { (rate / smoothing_speed).min(1.0) } else { 1.0 };
                table_force(points, x) * ramp
            }
        }
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// `points` read at `x`: linear between them, held outside.
fn table_force(points: &[(f64, f64)], x: f64) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return 0.0 };
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    points
        .windows(2)
        .find_map(|w| {
            let (a, b) = (w.first()?, w.get(1)?);
            (x >= a.0 && x < b.0).then(|| a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0))
        })
        .unwrap_or(last.1)
}

/// What an end-stop element does to a value that goes past its position.
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StopLaw {
    /// A one-sided spring-damper: `stiffness` (kg/s² for a length, mN·mm/rad for an angle) and
    /// `damping` (kg/s, mN·mm·s/rad).
    Compliant {
        stiffness: f64,
        #[serde(default)]
        damping: f64,
    },
    /// An end-of-stroke damper with its return spring. `stroke` (rad or mm) is how far it can be
    /// compressed; past it the damper is bottomed out (it damps no more, its spring holds at its
    /// full-stroke force) and the stop behind it takes over.
    Damper {
        stroke: f64,
        force: DamperForce,
        /// The return spring's stiffness (same units as a compliant stop's).
        #[serde(default)]
        return_stiffness: f64,
        /// Its force at the start of the compression (mN, or mN·mm).
        #[serde(default)]
        return_preload: f64,
    },
}

impl StopLaw {
    /// Checks the numbers; the message says which one is wrong.
    pub(crate) fn validate(&self) -> std::result::Result<(), String> {
        let fin = |x: f64| x.is_finite() && x.abs() < MAX_MAGNITUDE;
        let non_negative = |x: f64| fin(x) && x >= 0.0;
        match self {
            StopLaw::Compliant { stiffness, damping } => {
                if !(fin(*stiffness) && *stiffness > 0.0) || !non_negative(*damping) {
                    return Err("a compliant stop needs a stiffness above 0 and a damping of 0 or more".into());
                }
            }
            StopLaw::Damper { stroke, force, return_stiffness, return_preload } => {
                if !(fin(*stroke) && *stroke > 0.0) {
                    return Err("a damper's stroke must be above 0".into());
                }
                if !non_negative(*return_stiffness) || !non_negative(*return_preload) {
                    return Err("a damper's return stiffness and preload must be 0 or more".into());
                }
                match force {
                    DamperForce::Linear { c } | DamperForce::Quadratic { c } => {
                        if !non_negative(*c) {
                            return Err("a damper's coefficient must be 0 or more".into());
                        }
                    }
                    DamperForce::Table { points, smoothing_speed } => {
                        if !non_negative(*smoothing_speed) {
                            return Err("a damper's table smoothing speed must be 0 or more".into());
                        }
                        if points.is_empty() || points.len() > MAX_PROFILE_POINTS {
                            return Err(format!("a damper's table needs 1 to {MAX_PROFILE_POINTS} points"));
                        }
                        let ordered = points.windows(2).all(|w| matches!((w.first(), w.get(1)), (Some(a), Some(b)) if b.0 > a.0));
                        if !ordered || !points.iter().all(|(x, f)| fin(*x) && *x >= 0.0 && non_negative(*f)) {
                            return Err(
                                "a damper's table needs finite points with increasing compressions of 0 or more and forces of 0 or more".into()
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// What an impact was on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(tag = "kind", content = "index", rename_all = "snake_case")]
pub enum ImpactOn {
    /// A rigid stop: its place in [`crate::Model::stops`].
    Stop(usize),
    /// A compliant end-stop or a damper ([`crate::Force::EndStop`]): its place among the model's
    /// end-stop elements, in the order of [`crate::Model::forces`] (and in
    /// [`crate::Trajectory::stop_energy`]).
    EndStop(usize),
}

/// One impact on a rigid stop, a compliant end-stop or a damper. Values in the solver's units
/// (rad or mm, mN, mN·mm, µJ = kg·mm²/s²).
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct Impact {
    /// When the value reached the stop (s).
    pub time: f64,
    /// Which stop.
    pub on: ImpactOn,
    /// Which end of the value it guards.
    pub bound: Bound,
    /// The rate of the value toward the stop on arrival (rad/s or mm/s).
    pub arrival_speed: f64,
    /// The greatest force (mN) or torque (mN·mm) a compliant stop or a damper put on the value,
    /// at the instants the run stepped through. `None` for a rigid stop.
    pub peak_force: Option<f64>,
    /// The impulse (mN·s, mN·mm·s) of a rigid stop: the inertia it meets times the arrival
    /// speed. `None` for the others.
    pub impulse: Option<f64>,
    /// The energy the impact took out of the motion (µJ): the kinetic energy a rigid stop
    /// destroyed, or what a damper's or compliant stop's damping dissipated while the contact
    /// lasted.
    pub absorbed_energy: f64,
    /// The deepest compression of a damper (or penetration of a compliant stop) the impact reached (rad or mm).
    pub stroke_used: Option<f64>,
    /// Whether a damper was compressed to the end of its stroke.
    pub bottomed_out: bool,
}
