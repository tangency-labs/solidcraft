//! Multibody dynamics for SolidCraft (RFC #9719): rigid bodies with masses and inertias, held
//! together by joints, moved by gravity, springs, dampers and loads, integrated in time.
//!
//! The crate knows nothing of documents or occurrences: a [`Model`] lists bodies (mass,
//! inertia about the centre of mass, starting pose and velocities), joints between frames on
//! them ([`JointKind`]: rigid, revolute, slider, cylindrical, planar, ball), force elements
//! (point and joint spring-dampers, motors along joint values, loads), drives that make a joint
//! value follow a [`Profile`] in time, motion links (gears, racks, screws) between values,
//! joint value ranges that stop and hold a value at its limit ([`Stop`]), and compliant
//! end-stops and end-of-stroke dampers on joint values ([`StopLaw`], see `endstop.rs`);
//! [`simulate`] returns a [`Trajectory`] of poses, joint values and rates, joint reactions and
//! energies at a fixed output interval, with every impact on a stop ([`Impact`]). The assembly
//! layer maps occurrences and joints to it. [`loads`] has the mechanics of the loads on a body at
//! one instant (wrenches, cuts by Newton–Euler, bolt groups) that a part's load case reads a run
//! with.
//!
//! The formulation is the textbook one for constrained rigid bodies in maximal coordinates
//! (Lagrange multipliers, index-1 form, see `system.rs`), stepped by Runge–Kutta 4 or
//! Dormand–Prince 5(4) and projected back onto the joints after every step (`integrate.rs`).
//!
//! Units are the design's: mm, kg, s and radians, so forces are in mN (kg·mm/s²), torques in
//! mN·mm, stiffness in N/m (kg/s²) and gravity in mm/s² ([`STANDARD_GRAVITY`]).
//!
//! Every input is checked ([`Model::validate`], [`Settings::validate`]) and every size and loop
//! is capped ([`MAX_BODIES`], [`MAX_STEPS`], …): a bad model is an error, never a panic.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod endstop;
mod integrate;
mod linalg;
pub mod loads;
pub mod math;
mod model;
mod system;

use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::Vec3;
use solidcraft_values::wire::Arr;

pub use endstop::Bound;
pub use endstop::DamperForce;
pub use endstop::Impact;
pub use endstop::ImpactOn;
pub use endstop::MAX_IMPACTS;
pub use endstop::StopLaw;
pub use integrate::simulate;
pub use integrate::simulate_monitored;
pub use math::Mat3;
pub use math::Quat;
pub use model::Anchor;
pub use model::Body;
pub use model::Coord;
pub use model::Drive;
pub use model::Force;
pub use model::Integrator;
pub use model::Joint;
pub use model::JointKind;
pub use model::Link;
pub use model::MAX_BODIES;
pub use model::MAX_CONSTRAINT_ROWS;
pub use model::MAX_FORCES;
pub use model::MAX_JOINTS;
pub use model::MAX_MAGNITUDE;
pub use model::MAX_PROFILE_POINTS;
pub use model::MAX_PROJECTION_ITERATIONS;
pub use model::MAX_SAMPLES;
pub use model::MAX_STEPS;
pub use model::Marker;
pub use model::Model;
pub use model::Profile;
pub use model::STANDARD_GRAVITY;
pub use model::Settings;
pub use model::Stop;

/// Why a simulation could not run or stopped.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DynamicsError {
    #[error("the simulation was cancelled")]
    Cancelled,
    #[error("invalid model: {0}")]
    InvalidModel(String),
    #[error("invalid settings: {0}")]
    InvalidSettings(String),
    #[error("too large: {0}")]
    TooLarge(String),
    #[error("the joint equations could not be solved at t = {time} s")]
    Singular { time: f64 },
    #[error("the motion diverged at t = {time} s")]
    Diverged { time: f64 },
    #[error("the step needed at t = {time} s is below the smallest allowed")]
    StepTooSmall { time: f64 },
    #[error("the run needs more than the step limit (stopped at t = {time} s)")]
    StepLimit { time: f64 },
}

pub type Result<T> = std::result::Result<T, DynamicsError>;

/// A body's state at one time (world).
#[serde_with::serde_as]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyState {
    /// Centre of mass (mm).
    #[serde_as(as = "Arr")]
    pub position: Vec3,
    /// The body's axes (body → world).
    pub orientation: Quat,
    /// Velocity of the centre of mass (mm/s).
    #[serde_as(as = "Arr")]
    pub velocity: Vec3,
    /// Angular velocity (rad/s).
    #[serde_as(as = "Arr")]
    pub angular_velocity: Vec3,
    /// Acceleration of the centre of mass (mm/s²), as the equations of motion give it at this
    /// state (joint reactions, gravity, springs and loads included).
    #[serde(default)]
    #[serde_as(as = "Arr")]
    pub acceleration: Vec3,
    /// Angular acceleration (rad/s²), world axes.
    #[serde(default)]
    #[serde_as(as = "Arr")]
    pub angular_acceleration: Vec3,
}

/// A joint's state at one time.
#[serde_with::serde_as]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointResult {
    /// The joint's values ([`JointKind::values`]; radians and mm). A ball joint gives B's turn
    /// from A as a rotation vector in A's frame.
    pub values: Vec<f64>,
    /// Their rates (rad/s, mm/s); a ball joint gives the relative angular velocity in A's frame.
    pub rates: Vec<f64>,
    /// Which of `values` sit at a stop ([`Model::stops`]): `true` where a value is at its
    /// limit. Empty when no value has a stop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub at_stop: Vec<bool>,
    /// The force the joint puts on `b`'s side (world, mN). Joints whose equations repeat
    /// others' (a planar linkage of revolutes) share their reactions in one of many valid ways.
    #[serde_as(as = "Arr")]
    pub force: Vec3,
    /// The torque the joint puts on `b`'s side about its frame's origin (world, mN·mm).
    #[serde_as(as = "Arr")]
    pub torque: Vec3,
}

impl JointResult {
    /// The size of the reaction force (mN).
    pub fn force_size(&self) -> f64 {
        self.force.len()
    }
    /// The size of the reaction torque (mN·mm).
    pub fn torque_size(&self) -> f64 {
        self.torque.len()
    }
}

/// Energies at one time (kg·mm²/s² = µJ).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Energy {
    pub kinetic: f64,
    /// Potential energy of gravity, zero at the world origin.
    pub gravity: f64,
    /// Energy stored in springs, point and joint ones (preload included).
    pub spring: f64,
    /// Work put in since the start by motors, drives and loads.
    #[serde(default)]
    pub input: f64,
    /// Energy taken out since the start by dampers, end-stops and the impacts on stops.
    #[serde(default)]
    pub dissipated: f64,
}

impl Energy {
    /// Kinetic plus potential energy.
    pub fn total(&self) -> f64 {
        self.kinetic + self.gravity + self.spring
    }
    /// `total + dissipated − input`: constant along a run up to the integration error.
    pub fn balance(&self) -> f64 {
        self.total() + self.dissipated - self.input
    }
}

/// The system at one output time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Time (s).
    pub time: f64,
    pub bodies: Vec<BodyState>,
    pub joints: Vec<JointResult>,
    /// What each drive applies along its joint value to make it follow (mN·mm for an angle, mN
    /// for a distance), in [`Model::drives`] order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<f64>,
    pub energy: Energy,
    /// The largest constraint equation error (mm for points; directions are unitless).
    pub constraint_error: f64,
}

/// What a run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// Accepted steps.
    pub steps: usize,
    /// Rejected steps (adaptive integration).
    pub rejected: usize,
    /// The largest joint equation error at an output sample.
    pub max_constraint_error: f64,
    /// Joint equations that repeat others (the most at any sample).
    pub redundant_equations: usize,
}

/// A run's result: the samples at t = 0, one output interval, two, … up to the duration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trajectory {
    pub samples: Vec<Sample>,
    pub stats: Stats,
    /// Every impact on a stop ([`Model::stops`]) or an end-stop element ([`Force::EndStop`]), by
    /// time of arrival.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impacts: Vec<Impact>,
    /// The energy each end-stop element (in the order of [`ImpactOn::EndStop`]) took out over the
    /// whole run (µJ), whether or not its impacts were all recorded ([`MAX_IMPACTS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_energy: Vec<f64>,
}

#[cfg(test)]
mod endstop_tests;
#[cfg(test)]
mod loads_tests;
#[cfg(test)]
mod tests;
