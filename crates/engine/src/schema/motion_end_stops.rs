//! Parameter and result types for the joint-limit end-stops and end-of-stroke dampers of
//! `motion.simulate` (`cmd/motion_limits.rs`).

use schemars::JsonSchema;
use serde::Serialize;

use crate::schema::types::IdOrName;

/// Which end of a joint value's limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::DeserializePath, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LimitBound {
    /// The lower limit: stops the value going down.
    Min,
    /// The upper limit: stops the value going up.
    Max,
}

/// How the joints' motion limits stop the motion. Each saved limit of a simulated joint is a rigid
/// stop by default (a hard stop with no bounce: the value that reaches it loses its speed toward
/// it, and the impact is reported); a `stiffness` makes them compliant, one-sided spring-dampers
/// that only push back, both limits of a value alike. A compliant end-stop a value starts past
/// pushes it back at once. A value that a drive or a motion link imposes keeps its rigid stops
/// (the run says so).
#[derive(Clone, Debug, Default, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EndStopsParam {
    /// Makes every end-stop compliant: its stiffness, N/mm on a length, N·m/rad on an angle (> 0).
    pub stiffness: Option<f64>,
    /// Damping of the compliant end-stops (default 0), N·s/mm or N·m·s/rad; needs `stiffness`.
    pub damping: Option<f64>,
    /// End-stops that differ from the others, each {joint, index?, bound?, stiffness?, damping?}.
    pub limits: Option<Vec<EndStopOverride>>,
}

/// One limit (or both limits) of a joint value that stops differently from the rest.
#[derive(Clone, Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct EndStopOverride {
    /// The joint (id or name); it must be simulated and have the limit.
    pub joint: IdOrName,
    /// Which of its values (default 0).
    pub index: Option<usize>,
    /// Which limit (default both).
    pub bound: Option<LimitBound>,
    /// A compliant end-stop with this stiffness (> 0).
    pub stiffness: Option<f64>,
    /// Its damping (needs a stiffness, here or in `end_stops`).
    pub damping: Option<f64>,
}

/// How a damper's force follows the compression and its speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::DeserializePath, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DamperModelParam {
    /// `c·v`, with `c` in N·s/mm (N·m·s/rad on an angle).
    Linear,
    /// `c·v²`, with `c` in N·s²/mm² (N·m·s²/rad² on an angle).
    Quadratic,
    /// A force-stroke curve, `table`: [[stroke, force], ...]. It does not depend on the speed, except that it ramps up
    /// from nothing at rest to its full value over the first mm/s (deg/s) of compression speed (more with a long step on a
    /// light mass), so that a damper under a steady push settles instead of chattering.
    Table,
}

/// A damper's internal return spring: it pushes the value back out by `stiffness·x + preload`
/// (x the compression) whatever the speed.
#[derive(Clone, Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ReturnSpringParam {
    /// N/mm on a length, N·m/rad on an angle (≥ 0).
    pub stiffness: f64,
    /// Its force at the start of the stroke, N or N·m (default 0).
    pub preload: Option<f64>,
}

/// An end-of-stroke damper at one limit of a joint value. It is a force element that starts
/// `stroke` before the limit and is compressed as the value goes on toward it: while the
/// compression grows it resists with a force of the compression speed (`c·v`, `c·v²`) or of the
/// compression (`table`), and its return spring pushes back. The joint's end-stop behind it takes
/// over where the stroke is used up (the damper has bottomed out, and the run says so).
#[derive(Clone, Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DamperParam {
    /// The joint (id or name); it must be simulated and have a limit at `bound`.
    pub joint: IdOrName,
    /// Which of its values (default 0).
    pub index: Option<usize>,
    /// Which limit the damper is at.
    pub bound: LimitBound,
    /// How far it can be compressed, mm (degrees on an angle); at most the width of the limits
    /// (less the other damper's stroke, if the joint has one at the other limit too).
    pub stroke: f64,
    /// How its force follows the compression and speed (default "linear" with `c`, or "table" with `table`).
    pub model: Option<DamperModelParam>,
    /// The coefficient of "linear" and "quadratic" (≥ 0).
    pub c: Option<f64>,
    /// The points [stroke, force] of "table" (stroke in mm or degrees, from 0, increasing; force in N or N·m, ≥ 0): linear in between, held outside; the force ramps up with the speed over the first mm/s (deg/s), lengthened with a long fixed step on a light mass.
    pub table: Option<Vec<[f64; 2]>>,
    /// The internal return spring (default none).
    pub return_spring: Option<ReturnSpringParam>,
    /// What the damper can absorb in one impact, J: the run warns of an impact that absorbs more.
    pub max_energy_per_impact_j: Option<f64>,
    /// What it can absorb in an hour, J: the run warns when the energy it absorbed, over the
    /// simulated time and extrapolated to an hour, is more.
    pub max_energy_per_hour_j: Option<f64>,
}

/// What took the impact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::DeserializePath, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactElement {
    /// The rigid stop at a joint limit (a hard stop with no bounce).
    EndStop,
    /// A compliant end-stop at a joint limit.
    CompliantStop,
    /// A damper.
    Damper,
}

/// One impact of a joint value on an end-stop or a damper.
#[derive(Clone, Debug, PartialEq, Serialize, solidcraft_derive::DeserializePath, JsonSchema)]
pub struct ImpactReport {
    /// When the value reached it, s.
    pub time: f64,
    /// The joint, by id.
    pub joint: u64,
    /// Which of its values.
    pub index: usize,
    /// Which limit: "min" or "max".
    pub bound: LimitBound,
    /// What took the impact.
    pub element: ImpactElement,
    /// The speed of the value toward the stop on arrival: degrees/s on an angle, mm/s on a length.
    pub arrival_speed: f64,
    /// The greatest force (N) or torque (N·m) a damper or compliant stop put on the value, at the
    /// instants the run stepped through; left out for a rigid end-stop (its force is an impulse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_force: Option<f64>,
    /// The impulse of a rigid end-stop, N·s or N·m·s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse: Option<f64>,
    /// The energy the impact took out of the motion, J: the kinetic energy a rigid stop took
    /// from what it stopped, or what the damping dissipated during the contact (a damper's
    /// return spring gives its part back).
    pub absorbed_energy_j: f64,
    /// A damper's deepest compression, or a compliant stop's penetration: mm or degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_used: Option<f64>,
    /// Whether the damper was compressed to the end of its stroke (dampers only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottomed_out: Option<bool>,
}
