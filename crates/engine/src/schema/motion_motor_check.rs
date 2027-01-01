//! Contract and result types for `motion.motor_check` (`cmd/motion_motor_check.rs`): whether the
//! motors and the supply of a mechanism can deliver what a motion run asks of them.
//!
//! Units: SI and those of `motion.simulate` for the joint's own numbers (N·m and deg/s for an
//! angle, N and mm/s for a length). A motor's numbers are at its own shaft.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::schema::motion_load_case::ExportFormat;
use crate::schema::motion_simulate::SimulateParams;
use crate::schema::types::IdOrName;

/// Check a motion run against the motors that shall drive it and the supply they share: the
/// current and voltage each instant takes and what there is, where that first falls short, the
/// losses and the energy fed back. The run is that of `motion.simulate` and stays as it is: a
/// motor that can't follow is reported, not simulated. Steady-state brushed DC motors.
/// Read-only: the design does not move.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct MotorCheckParams {
    /// The run, with the inputs `motion.simulate` takes. Its `output_interval` sets the instants
    /// checked. Its `output_path`, `summary_only` and `include_reactions` are not accepted here.
    pub simulation: SimulateParams,
    /// The axes, each a joint value and the motor on it (1 to 64).
    pub axes: Vec<MotorAxisParam>,
    /// The supply all the axes share.
    pub supply: SupplyParam,
    /// How often the run repeats, s (at least its duration, the default): the motors are off and
    /// at rest for the remainder. RMS currents and average losses are over this time.
    pub duty_period: Option<f64>,
    /// Return every instant of the axes and the supply (default false: peaks, sums and intervals
    /// only). A file written with `output_path` always holds every instant.
    pub include_samples: Option<bool>,
    /// Also write the check to this file (the files an agent may write only): JSON, the whole
    /// result with every instant, or CSV, one row per instant and axis (see `format`).
    pub output_path: Option<String>,
    /// "json" or "csv" (default: "csv" for a path ending in .csv, otherwise "json").
    pub format: Option<ExportFormat>,
}

/// What of the run a motor has to deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DemandSource {
    /// What the run's drive on the joint value takes to make it follow.
    Drive,
    /// The effort of the run's motors (`forces`) on the joint value.
    Motor,
}

/// A joint value and the motor on it.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct MotorAxisParam {
    /// The joint (id or name); the run must simulate it.
    pub joint: IdOrName,
    /// Which of its values (default 0).
    pub index: Option<usize>,
    /// What the motor has to deliver: the run's "drive" on the value or its "motor" forces.
    /// Default: the drive when there is one, otherwise the motors.
    pub source: Option<DemandSource>,
    pub motor: MotorParam,
    /// What is between the motor's shaft and the joint (default: nothing, direct drive).
    pub transmission: Option<TransmissionParam>,
    /// The converter between the supply and the motor (default: an ideal one at full duty).
    pub converter: Option<ConverterParam>,
    /// Whether the moving parts of the run already include the rotor's inertia. Needed with
    /// `motor.rotor_inertia`: when false, the torque that speeds the rotor up is added.
    pub load_includes_rotor_inertia: Option<bool>,
}

/// A brushed DC motor. The check names every number it lacks.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct MotorParam {
    /// What the motor is called in the result (default: the joint's name).
    pub name: Option<String>,
    /// The part (occurrence id or name) that is the motor, for a thermal analysis of its loss.
    pub occurrence: Option<IdOrName>,
    /// Kt, N·m/A. Needed.
    pub torque_constant: Option<f64>,
    /// Ke, V·s/rad. Needed; the same number as Kt for a motor without iron losses.
    pub back_emf_constant: Option<f64>,
    /// Winding resistance, ohm, at the temperature it runs at. Needed.
    pub resistance: Option<f64>,
    /// The rotor's inertia about its shaft, kg·mm² (1 kg·cm² = 100 kg·mm²).
    pub rotor_inertia: Option<f64>,
    /// The largest current at any instant, A.
    pub peak_current: Option<f64>,
    /// The current the winding carries for good, A: compared with the RMS current over the duty
    /// period, and what overloads are counted from.
    pub continuous_current: Option<f64>,
}

/// A reduction or a screw between the motor and the joint value.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct TransmissionParam {
    /// Motor turns per turn of the joint (> 0, default 1). For angles.
    pub ratio: Option<f64>,
    /// How far the joint moves in one motor turn, mm (> 0). For lengths, where it is needed.
    pub lead: Option<f64>,
    /// Whether the motor turns backwards while the joint value grows (default false).
    pub reversed: Option<bool>,
    /// Share of the power that gets through, both ways (above 0, at most 1; default 1).
    pub efficiency: Option<f64>,
}

/// The power electronics of one motor, able to drive and brake both ways round.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ConverterParam {
    /// The largest share of the supply's voltage the motor gets (above 0, at most 1; default 1).
    pub max_duty: Option<f64>,
    /// Share of the power that gets through, both ways (above 0, at most 1; default 1).
    pub efficiency: Option<f64>,
    /// What it takes at all times of the run, W (default 0).
    pub standing_loss: Option<f64>,
}

/// The supply the axes share.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SupplyParam {
    /// Its voltage, V, held at any load. Needed.
    pub voltage: Option<f64>,
    /// The largest current at any instant, A.
    pub peak_current: Option<f64>,
    /// The current it gives for good, A: compared with the RMS current over the duty period, and
    /// what overloads are counted from.
    pub continuous_current: Option<f64>,
    /// Whether it takes power back that braking axes return and no other axis uses.
    pub accepts_regeneration: Option<bool>,
}

/// A limit a stretch of the run is past.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MotorLimit {
    /// The voltage the converter can give the motor.
    Voltage,
    /// The peak current of the motor or the supply.
    PeakCurrent,
    /// The continuous current of the motor or the supply: an overload, allowed for a while.
    ContinuousCurrent,
    /// Power comes back and the supply doesn't take it.
    Regeneration,
}

/// A stretch of the run past a limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LimitInterval {
    pub limit: MotorLimit,
    /// Where it starts and ends, s of the run; between two instants, where the straight line
    /// between them passes the limit.
    pub start_s: f64,
    pub end_s: f64,
    /// The first and the last instant in it, as the samples of the run count them (from 0).
    pub first_sample: usize,
    pub last_sample: usize,
    /// The instant furthest past the limit.
    pub worst_s: f64,
    /// What it takes there, and the limit: V for a voltage, A for a current, W for a regeneration.
    pub required: f64,
    pub available: f64,
}

/// The first stretch of the run that can't be driven as asked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FirstInfeasible {
    /// The axis it is on (its place in `axes`); none for the supply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<usize>,
    /// The motor's name, or "supply".
    pub name: String,
    #[serde(flatten)]
    pub interval: LimitInterval,
}

/// The largest size a number reaches (kept with its sign), and when it first does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Peak {
    pub value: f64,
    pub time_s: f64,
}

/// A motor at one instant of the run, at its own shaft unless said otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotorSample {
    pub time: f64,
    /// What the joint value asks for: N·m for an angle, N for a length.
    pub joint_effort: f64,
    /// Its rate: deg/s or mm/s.
    pub joint_velocity: f64,
    pub speed_rad_s: f64,
    pub torque_nm: f64,
    /// What the voltage and the peak current allow at this speed, in the direction asked for.
    /// null: no current in that direction, not even 0, keeps both.
    pub available_torque_nm: Option<f64>,
    pub current_a: f64,
    /// null as for the torque.
    pub available_current_a: Option<f64>,
    pub voltage_v: f64,
    /// Torque times speed; negative while the mechanism drives the motor.
    pub mechanical_power_w: f64,
    /// The winding's heat, R·I².
    pub copper_loss_w: f64,
    /// The converter's heat.
    pub converter_loss_w: f64,
    /// What the axis takes from the supply; negative while it feeds back.
    pub supply_power_w: f64,
}

/// The supply at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SupplySample {
    pub time: f64,
    /// The sum over the axes; what one feeds back another uses first.
    pub power_w: f64,
    pub current_a: f64,
    /// What comes back and the supply doesn't take.
    pub rejected_w: f64,
}

/// The energies of an axis over one run, J.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotorEnergy {
    /// The work the run puts in along the joint value, in all.
    pub joint_work_j: f64,
    /// The work the motor does while it drives, and what it takes up while it brakes.
    pub driving_work_j: f64,
    pub braking_work_j: f64,
    /// Heat of the winding.
    pub copper_loss_j: f64,
    /// Heat of the converter.
    pub converter_loss_j: f64,
    /// Taken from the supply, and fed back to it, after the converter.
    pub drawn_j: f64,
    pub returned_j: f64,
}

/// A motor's heat for a thermal analysis: a loss in W over time (`samples[].copper_loss_w`), of
/// the winding alone, that repeats every `duty_period_s`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotorHeat {
    pub motor: String,
    /// The part that is the motor, when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<u64>,
    pub duty_period_s: f64,
    pub average_loss_w: f64,
    pub peak_loss_w: f64,
    /// Heat of one period, J.
    pub energy_j: f64,
}

/// Where the joint's and the motor's numbers part: what the check was made with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotorShaft {
    /// Motor radians per joint radian, or per mm for a length; negative when it turns backwards.
    pub ratio: f64,
    pub transmission_efficiency: f64,
    pub converter_efficiency: f64,
    /// The largest voltage the converter gives the motor, V.
    pub available_voltage_v: f64,
    /// The rotor inertia whose torque was added, kg·mm² (0: none given, or the run includes it).
    pub added_rotor_inertia_kg_mm2: f64,
}

/// An axis of the check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotorAxisResult {
    /// The motor's name.
    pub name: String,
    pub joint: u64,
    pub joint_name: String,
    pub index: usize,
    /// Whether the joint value is an angle (N·m, deg/s) or a length (N, mm/s).
    pub angle: bool,
    pub source: DemandSource,
    pub shaft: MotorShaft,
    /// Whether voltage and peak current suffice at every instant.
    pub feasible: bool,
    /// Whether the RMS current over the duty period is within the continuous one; none when that isn't given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_continuous: Option<bool>,
    pub peak_torque_nm: Peak,
    pub peak_speed_rad_s: Peak,
    pub peak_current_a: Peak,
    pub peak_voltage_v: Peak,
    pub peak_mechanical_power_w: Peak,
    /// Root mean squares over the duty period.
    pub rms_torque_nm: f64,
    pub rms_current_a: f64,
    pub energy: MotorEnergy,
    pub heat: MotorHeat,
    /// The stretches past the voltage or the peak current, by time.
    pub infeasible: Vec<LimitInterval>,
    /// The stretches past the continuous current, by time.
    pub overloads: Vec<LimitInterval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<MotorSample>,
}

/// The supply of the check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SupplyResult {
    pub voltage_v: f64,
    /// Whether the peak current is enough at every instant.
    pub feasible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_continuous: Option<bool>,
    pub peak_current_a: Peak,
    pub rms_current_a: f64,
    pub peak_power_w: Peak,
    /// Energy given, taken back, and fed back that it doesn't take, J per run.
    pub drawn_j: f64,
    pub returned_j: f64,
    pub rejected_j: f64,
    /// Energy one axis fed back and another used at the same time, J per run.
    pub shared_j: f64,
    pub infeasible: Vec<LimitInterval>,
    /// The stretches past the continuous current, and those where it doesn't take power back.
    pub overloads: Vec<LimitInterval>,
    pub regeneration: Vec<LimitInterval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<SupplySample>,
}

/// What `motion.motor_check` returns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MotorCheckResult {
    /// Whether every motor and the supply can follow the run: voltage and peak currents.
    pub feasible: bool,
    /// Whether they can keep repeating it: the RMS currents against the continuous ones; none
    /// when no continuous current is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_continuous: Option<bool>,
    /// The first stretch that can't be driven as asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_infeasible: Option<FirstInfeasible>,
    /// The run's length, how often it repeats, and its number of instants.
    pub duration_s: f64,
    pub duty_period_s: f64,
    pub instants: usize,
    pub axes: Vec<MotorAxisResult>,
    pub supply: SupplyResult,
    /// What was taken as ideal or left out because it wasn't given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    /// The checks that could not be made, and the input each needs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// The file the check was written to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
}
