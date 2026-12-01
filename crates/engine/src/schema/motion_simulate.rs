//! Contract and result types for `motion.simulate` (`cmd/motion_simulate.rs`).

use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::schema::motion_end_stops::{DamperParam, EndStopsParam, ImpactReport};
use crate::schema::types::IdOrName;

/// Simulate the assembly's moving rigid groups as rigid bodies under gravity, through its joints
/// and motion links, from where they are now and at rest. Read-only: the design does not move.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SimulateParams {
    /// Simulated time, s (> 0, at most 3600).
    pub duration: f64,
    /// Integration step, s (default 0.001).
    pub step: Option<f64>,
    /// Time between the samples returned, s (default: duration / 100; at least the step with "rk4").
    pub output_interval: Option<f64>,
    /// Gravity, mm/s² (default [0, 0, −9806.65]: standard gravity along −Z).
    pub gravity: Option<[f64; 3]>,
    /// How the equations are stepped: "rk4" (default: fixed steps of `step`) or an adaptive
    /// Dormand–Prince 5(4) with error control, {"type": "adaptive", "rel_tol"?, "abs_tol"?,
    /// "min_step"?, "max_step"?} (tolerances default 1e-6, steps 1e-9 s to the output interval;
    /// `step` is then unused).
    pub integrator: Option<IntegratorParam>,
    /// Imposed motions: joint values made to follow a profile (the run reports what they take),
    /// each {joint, index?, profile} or {study, duration?}. Units: degrees for angular values and
    /// mm for linear ones (rates per second); the profile should start at the joint's own value.
    pub drives: Option<Vec<DriveParam>>,
    /// A motion study followed as drives over the simulated duration (as `drives: [{study}]`).
    pub study: Option<IdOrName>,
    /// Force elements: motors, joint springs, springs between two parts and loads. Units: N, N·m,
    /// mm, degrees, N/mm, N·m/rad (see each).
    pub forces: Option<Vec<ForceParam>>,
    /// Apply the damping of `joint.dynamics` as a damper on each joint value (default false: joint
    /// dynamics are ignored; friction is not simulated).
    pub use_joint_dynamics: Option<bool>,
    /// How the joints' motion limits stop the motion (a rigid stop by default, or a compliant
    /// end-stop with a stiffness and damping): {stiffness?, damping?, limits?: [{joint, index?,
    /// bound?, stiffness?, damping?}]}.
    pub end_stops: Option<EndStopsParam>,
    /// End-of-stroke dampers at joint limits, each {joint, index?, bound, stroke, model?, c?, table?,
    /// return_spring?, max_energy_per_impact_j?, max_energy_per_hour_j?}; the run reports every
    /// impact and warns when one exceeds a damper's energy capacity.
    pub dampers: Option<Vec<DamperParam>>,
    /// Return the force and torque each joint puts on its B side at every sample (default false).
    pub include_reactions: Option<bool>,
    /// Return the `summary` only, no samples (default false).
    pub summary_only: Option<bool>,
    /// Also write the whole result, samples included, to this JSON file.
    pub output_path: Option<String>,
    /// Use the mass values saved with `component.physical_override` (replacing or added to those
    /// worked out from a component's bodies, with their centre of mass and inertia when given),
    /// as `assembly.mass_properties` does. Default false: every body at its material's density.
    #[serde(default)]
    pub apply_overrides: Option<bool>,
}

/// A fixed-step integrator's name.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FixedIntegrator {
    /// Classical fourth-order Runge–Kutta with the run's `step`.
    Rk4,
}

/// The adaptive integrator's name.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdaptiveTag {
    Adaptive,
}

/// Dormand–Prince 5(4) with error control.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AdaptiveIntegrator {
    #[serde(rename = "type")]
    pub kind: AdaptiveTag,
    /// Relative error tolerance (default 1e-6).
    pub rel_tol: Option<f64>,
    /// Absolute error tolerance (default 1e-6).
    pub abs_tol: Option<f64>,
    /// Smallest step, s (default 1e-9).
    pub min_step: Option<f64>,
    /// Largest step, s (default: the output interval).
    pub max_step: Option<f64>,
}

/// "rk4", or an adaptive integrator.
#[derive(Clone, Debug, JsonSchema)]
#[serde(untagged)]
pub enum IntegratorParam {
    Fixed(FixedIntegrator),
    Adaptive(AdaptiveIntegrator),
}

impl<'de> Deserialize<'de> for IntegratorParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        match v {
            serde_json::Value::String(_) => serde_json::from_value(v)
                .map(IntegratorParam::Fixed)
                .map_err(|_| D::Error::custom("`integrator` must be \"rk4\" or {\"type\": \"adaptive\", ...}")),
            serde_json::Value::Object(_) => {
                serde_json::from_value(v).map(IntegratorParam::Adaptive).map_err(|e| D::Error::custom(format!("`integrator`: {e}")))
            }
            _ => Err(D::Error::custom("`integrator` must be \"rk4\" or {\"type\": \"adaptive\", ...}")),
        }
    }
}

/// A value along time (s). Its numbers are in the units of what it describes: degrees (and
/// degrees per second) for an angular drive, mm for a linear one, N·m for a motor on an angular
/// value, N for one on a linear value. `phase` is in degrees and `frequency` in Hz.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProfileParam {
    /// `value`.
    Constant { value: f64 },
    /// `value + rate·t` (value default: a drive's joint value now, 0 for a motor).
    Linear { value: Option<f64>, rate: f64 },
    /// From `from` to `to` between `start` (default 0) and `start + duration`, along a cycloidal
    /// step whose speed and acceleration start and end at zero.
    Ramp {
        from: f64,
        to: f64,
        #[serde(default)]
        start: f64,
        duration: f64,
    },
    /// `offset + amplitude·sin(2π·frequency·t + phase)`.
    Harmonic {
        #[serde(default)]
        offset: f64,
        amplitude: f64,
        frequency: f64,
        #[serde(default)]
        phase: f64,
    },
    /// [time, value] points, times increasing: linear in between, held before the first and
    /// after the last.
    Table { points: Vec<[f64; 2]> },
}

/// A joint value made to follow a profile.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct JointDrive {
    /// The joint (id or name); it must be simulated.
    pub joint: IdOrName,
    /// Which of its values (default 0).
    pub index: Option<usize>,
    pub profile: ProfileParam,
}

/// The joint values of a motion study followed as drives.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct StudyDrive {
    /// The motion study (id or name).
    pub study: IdOrName,
    /// Seconds the study's whole timeline takes (default: the simulated duration).
    pub duration: Option<f64>,
}

/// A drive: a joint value on a profile, or a motion study.
#[derive(Clone, Debug, JsonSchema)]
#[serde(untagged)]
pub enum DriveParam {
    Joint(JointDrive),
    Study(StudyDrive),
}

impl<'de> Deserialize<'de> for DriveParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        let (has_study, has_joint) = (v.get("study").is_some(), v.get("joint").is_some());
        if has_study && !has_joint {
            serde_json::from_value(v).map(DriveParam::Study).map_err(|e| D::Error::custom(format!("a study drive: {e}")))
        } else if has_joint && !has_study {
            serde_json::from_value(v).map(DriveParam::Joint).map_err(|e| D::Error::custom(format!("a drive: {e}")))
        } else {
            Err(D::Error::custom("a drive is {joint, index?, profile} or {study, duration?}"))
        }
    }
}

/// A point of a part, or of the ground.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct AnchorParam {
    /// The occurrence (id or name); a grounded one, or 0 (the root), is the ground.
    pub occurrence: IdOrName,
    /// The point in world mm where the run starts (default: the part's centre of mass, or the
    /// world origin on the ground).
    pub point: Option<[f64; 3]>,
}

/// A force element.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ForceParam {
    /// A motor: an effort (N·m on an angular value, N on a linear one) along a joint value, on a
    /// profile; it pushes B's side forward.
    Motor { joint: IdOrName, index: Option<usize>, effort: ProfileParam },
    /// A spring and damper on a joint value: it pushes back by `stiffness·(value − rest) +
    /// damping·rate`. Angular values: N·m/rad and N·m·s/rad, `rest` in degrees. Linear values:
    /// N/mm and N·s/mm, `rest` in mm.
    JointSpring { joint: IdOrName, index: Option<usize>, stiffness: f64, damping: Option<f64>, rest: Option<f64> },
    /// A spring and damper between two points: its tension is `stiffness·(length − free_length) +
    /// damping·(rate of length) + preload`. Stiffness in N/mm, damping in N·s/mm, free_length in
    /// mm, preload in N.
    Spring { a: AnchorParam, b: AnchorParam, stiffness: f64, damping: Option<f64>, free_length: f64, preload: Option<f64> },
    /// A constant force (N, world) at a point of a moving part, and a constant torque (N·m, world).
    Load {
        occurrence: IdOrName,
        /// World mm where the run starts (default: the centre of mass).
        point: Option<[f64; 3]>,
        force: Option<[f64; 3]>,
        torque: Option<[f64; 3]>,
    },
}

/// A rigid group's frame at one time (world, mm): its origin and unit axes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GroupPose {
    pub group: usize,
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
}

/// A joint's values at one time, in the units `joint.list` gives (degrees and mm).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JointValues {
    pub joint: u64,
    pub values: Vec<f64>,
    /// Which of `values` sit at a saved limit (present only when the joint has saved limits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_stop: Option<Vec<bool>>,
}

/// Energies at one time, J.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationEnergy {
    pub kinetic: f64,
    /// Gravity's potential energy, zero at the world origin.
    pub potential: f64,
    /// Work put in since the start by drives, motors and loads (only when the run has any).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    /// Energy stored in springs, joint springs included (only with `forces` or `use_joint_dynamics`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spring: Option<f64>,
    /// Energy taken out since the start by dampers (only with `forces` or `use_joint_dynamics`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dissipated: Option<f64>,
}

/// What a joint puts on its B side at one time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JointReaction {
    pub joint: u64,
    /// World force, N.
    pub force: [f64; 3],
    /// World torque about the joint frame's origin, N·m.
    pub torque: [f64; 3],
}

/// What a drive takes at one time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriveSample {
    pub joint: u64,
    pub index: usize,
    /// What the drive applies along the value: N·m for an angle, N for a distance.
    pub effort: f64,
    /// The value's rate: degrees/s for an angle, mm/s for a distance.
    pub velocity: f64,
    /// Effort times rate, W.
    pub power_w: f64,
}

/// A joint's reaction over the run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JointSummary {
    pub joint: u64,
    /// Largest force magnitude over the output samples, N.
    pub max_force_n: f64,
    /// Root mean square of the force magnitude over the output samples, N.
    pub rms_force_n: f64,
    /// Largest torque magnitude over the output samples, N·m.
    pub max_torque_nm: f64,
    pub rms_torque_nm: f64,
}

/// A drive over the run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DriveSummary {
    pub joint: u64,
    pub index: usize,
    /// Largest absolute effort over the output samples (N·m or N).
    pub max_effort: f64,
    pub rms_effort: f64,
    /// Largest absolute power, W.
    pub max_power_w: f64,
    pub rms_power_w: f64,
}

/// Peaks and root mean squares over the output samples (each counting once).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationSummary {
    pub joints: Vec<JointSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<DriveSummary>,
}

/// The assembly at one time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulationSample {
    /// s.
    pub time: f64,
    /// Every moving rigid group's frame.
    pub groups: Vec<GroupPose>,
    pub joints: Vec<JointValues>,
    pub energy: SimulationEnergy,
    /// Every simulated joint's reaction (when `include_reactions` is true).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<JointReaction>,
    /// What each drive takes, in the order given (when there are drives).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<DriveSample>,
}

/// A moving rigid group of the run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulatedGroup {
    pub group: usize,
    /// Its occurrences (as `assembly.mass_properties` lists them).
    pub occurrences: Vec<u64>,
    pub mass_kg: f64,
}

/// What `motion.simulate` returns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimulateResult {
    pub groups: Vec<SimulatedGroup>,
    /// The joints simulated (between two rigid groups, one at least moving), by id.
    pub joints: Vec<u64>,
    /// The motion links simulated, by index.
    pub links: Vec<usize>,
    /// Empty with `summary_only`.
    pub samples: Vec<SimulationSample>,
    /// Integration steps taken.
    pub steps: usize,
    /// Maximum absolute constraint-equation residual at output samples.
    /// Translation equations use mm. Angular links use radians, and axis alignment
    /// equations use dimensionless residuals.
    #[serde(alias = "max_constraint_error_mm")]
    pub max_constraint_error: f64,
    /// Joint equations that repeat others (a planar linkage of revolutes).
    pub redundant_equations: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// With `apply_overrides`, present (false) only when a body adds 0 kg or uses the default
    /// material; `incomplete_mass_bodies` lists them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_complete: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete_mass_bodies: Vec<super::mass_properties::IncompleteMassBody>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// Peaks and RMS values (with drives, forces, `include_reactions` or `summary_only`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<SimulationSummary>,
    /// Every impact on a joint limit's end-stop or on a damper, by time (when there are any; at most
    /// the first 1000 are listed, with a warning).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impacts: Vec<ImpactReport>,
    /// The file the whole result was written to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
}

#[cfg(test)]
#[path = "motion_simulate_tests.rs"]
mod tests;
