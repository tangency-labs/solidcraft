//! `motion.motor_check` (#44185): whether the motors on a mechanism's joints and the supply they
//! share can deliver what a motion run asks for, and what heat and feedback the cycle makes.
//!
//! It runs the simulation of `motion.simulate` (a child of that module, like `motion.load_case`)
//! and reads the effort and the rate of each axis at the same instants, so the requested motion
//! stays as it is. The equations are in `solidcraft_dynamics::motor`; this file maps inputs and
//! names what is missing. `docs/motion-motor-check.md` has the model and its limits.

use std::collections::BTreeSet;
use std::f64::consts::TAU;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;
use solidcraft_doc::joints::JointKind;
use solidcraft_dynamics as dyn_;
use solidcraft_dynamics::motor::{self, Converter, Demand, Gearing, Motor, State, SupplyState};
use solidcraft_dynamics::{Coord, Force, Model};

use super::{Mapping, inputs, load_case, model_of};
use crate::cmd::CommandSpec;
use crate::cmd::joints::{joint_id, occurrence_id};
use crate::params::bad;
use crate::schema::motion_motor_check::{
    DemandSource, ExportFormat, FirstInfeasible, LimitInterval, MotorAxisParam, MotorAxisResult, MotorCheckParams, MotorCheckResult, MotorEnergy,
    MotorHeat, MotorLimit, MotorSample, MotorShaft, Peak, SupplyParam, SupplyResult, SupplySample,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[cfg(test)]
#[path = "motion_motor_check_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

const CMD: &str = "motion.motor_check";
const CONTRACT: TypedContract<MotorCheckParams> = TypedContract::new();

/// Most axes in a call.
const MAX_AXES: usize = 64;
/// Most numbers a check holds.
const MAX_OUTPUT: usize = 2_000_000;
/// The largest number an input takes: far past any motor, and its powers stay finite.
const MAX_INPUT: f64 = 1e12;
/// How far Kt and Ke may be apart, as a share of the larger, before the result says so.
const CONSTANTS_APART: f64 = 0.01;
/// kg·m² in a kg·mm².
const KG_M2: f64 = 1e-6;

pub(crate) static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Motor and Supply Check", crate::checked!("motion.motor_check", run))
    .icon("play")
    .noundo()
    .enabled(super::enabled)
    .contract(&CONTRACT)
    .output(output_schema_for::<MotorCheckResult>)
    .params(
        "simulation: {duration, step?, output_interval?, gravity?, integrator?, drives?, study?, forces?, use_joint_dynamics?, require_closure?, end_stops?, dampers?} (the run, \
         the inputs of motion.simulate; its output_path, summary_only and include_reactions are not accepted here; output_interval sets the instants checked); \
         axes: [{joint: id|name, index?: 0, source?: drive|motor (what the motor has to deliver: the run's drive on the value, the default when there is one, or its motor forces), \
         motor: {name?, occurrence?: id|name (the part that is the motor), torque_constant (Kt, N·m/A), back_emf_constant (Ke, V·s/rad), resistance (ohm), \
         rotor_inertia? (kg·mm²), peak_current? (A), continuous_current? (A)}, \
         transmission?: {ratio? (motor turns per joint turn, default 1; angles), lead? (mm of joint travel per motor turn; needed for lengths), reversed?: bool, efficiency? (above 0 to 1, default 1)}, \
         converter?: {max_duty? (above 0 to 1, default 1), efficiency? (above 0 to 1, default 1), standing_loss? (W, default 0)}, \
         load_includes_rotor_inertia?: bool (needed with rotor_inertia: false adds the torque that speeds the rotor up)}]; \
         supply: {voltage (V), peak_current? (A), continuous_current? (A), accepts_regeneration?: bool}; \
         duty_period?: s (default the duration: how often the run repeats, the motors off for the remainder); \
         include_samples?: bool (default false); \
         output_path?: file path (also writes the check, every instant included, as JSON or CSV; the files an agent may write only); \
         format?: \"json\"|\"csv\" (default csv for a path ending in .csv, else json). Steady-state brushed DC motors: V = R·I + Ke·ω, T = Kt·I. Every number that is needed and \
         missing is named in one error \
         → feasible (voltage and peak currents suffice throughout), within_continuous? (RMS currents over the duty period against the continuous ones), \
         first_infeasible?: {axis?, name, limit: voltage|peak_current, start_s, end_s, first_sample, last_sample, worst_s, required, available}, duration_s, duty_period_s, instants, \
         axes: [{name, joint, joint_name, index, angle, source, shaft: {ratio, transmission_efficiency, converter_efficiency, available_voltage_v, added_rotor_inertia_kg_mm2}, feasible, \
         within_continuous?, peak_torque_nm, peak_speed_rad_s, peak_current_a, peak_voltage_v, peak_mechanical_power_w: {value, time_s}, rms_torque_nm, rms_current_a, \
         energy: {joint_work_j, driving_work_j, braking_work_j, copper_loss_j, converter_loss_j, drawn_j, returned_j}, \
         heat: {motor, occurrence?, duty_period_s, average_loss_w, peak_loss_w, energy_j} (the winding's), infeasible: [interval], overloads: [interval] (past the continuous current), \
         samples?: [{time, joint_effort (N·m or N), joint_velocity (deg/s or mm/s), speed_rad_s, torque_nm, available_torque_nm|null, current_a, available_current_a|null (null: no current in \
         the direction asked for keeps both the voltage and the peak current), voltage_v, \
         mechanical_power_w, copper_loss_w, converter_loss_w, supply_power_w}]}], \
         supply: {voltage_v, feasible, within_continuous?, peak_current_a, rms_current_a, peak_power_w, drawn_j, returned_j, rejected_j, shared_j, infeasible, overloads, \
         regeneration: [interval] (power comes back that it doesn't take), samples?: [{time, power_w, current_a, rejected_w}]}, \
         assumptions?, unchecked? (checks that need an input that wasn't given), warnings?, output_path?. \
         The run is never changed: what a motor that falls short would really do needs a new run with its available torque. Read-only: the design does not move",
    )];

/// An error of the simulation's builders, under this command's name.
fn rebrand(e: EngineError) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(CMD, msg),
        other => other,
    }
}

/// Reads the numbers of a check and gathers the names of those that are missing, so that one
/// error names them all.
#[derive(Default)]
struct Numbers {
    missing: Vec<String>,
}

impl Numbers {
    fn checked(name: &str, v: f64, zero: bool) -> Result<f64> {
        if v.is_finite() && v < MAX_INPUT && (v > 0.0 || (zero && v == 0.0)) {
            Ok(v)
        } else {
            Err(bad(CMD, format!("`{name}` must be a {} number", if zero { "positive or zero" } else { "positive" })))
        }
    }
    /// A number the check can't do without; 1 stands in for a missing one until the error.
    fn needed(&mut self, name: &str, v: Option<f64>) -> Result<f64> {
        match v {
            Some(v) => Self::checked(name, v, false),
            None => {
                self.missing.push(format!("`{name}`"));
                Ok(1.0)
            }
        }
    }
    fn limit(name: &str, v: Option<f64>) -> Result<Option<f64>> {
        v.map(|v| Self::checked(name, v, false)).transpose()
    }
    /// A share above 0 and at most 1.
    fn share(name: &str, v: Option<f64>) -> Result<f64> {
        match v {
            None => Ok(1.0),
            Some(v) if v > 0.0 && v <= 1.0 => Ok(v),
            Some(_) => Err(bad(CMD, format!("`{name}` must be above 0 and at most 1"))),
        }
    }
}

/// An axis ready to be checked.
struct Axis {
    name: String,
    joint: u64,
    joint_name: String,
    /// The value it is on, in the solver's model.
    at: Coord,
    angle: bool,
    source: DemandSource,
    occurrence: Option<u64>,
    motor: Motor,
    gearing: Gearing,
    converter: Converter,
}

/// The simulated joint value an axis names.
fn value_of(s: &Session, map: &Mapping, p: &MotorAxisParam) -> Result<(u64, Coord, bool)> {
    let id = joint_id(s, Some(&Value::String(p.joint.0.clone())), CMD)?;
    let index = p.index.unwrap_or(0);
    let found = map.joints.iter().enumerate().find(|(_, (j, _))| *j == id);
    let Some((slot, (_, kind))) = found else {
        return Err(bad(CMD, format!("joint `{}` is not simulated (it must join two rigid groups, one of them moving)", p.joint.0)));
    };
    if !matches!(kind, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical | JointKind::Planar) {
        return Err(bad(CMD, format!("joint `{}`: a {kind:?} joint has no value a motor can act on", p.joint.0)));
    }
    if index >= kind.dofs().len() {
        return Err(bad(CMD, format!("joint `{}` has no value {index}", p.joint.0)));
    }
    Ok((id, Coord::new(slot, index), kind.is_angle(index)))
}

/// The run's drive on a value, by its place among the drives.
fn drive_on(model: &Model, at: Coord) -> Option<usize> {
    model.drives.iter().position(|d| d.at == at)
}

fn motor_on(model: &Model, at: Coord) -> bool {
    model.forces.iter().any(|f| matches!(f, Force::Motor { at: on, .. } if *on == at))
}

/// Axis `i` with its numbers checked; what is missing goes to `numbers`, what is taken as ideal
/// to `assumptions`, and the checks that can't be made to `unchecked`.
fn axis_of(
    s: &Session,
    (model, map): (&Model, &Mapping),
    (i, p): (usize, &MotorAxisParam),
    supply_voltage: f64,
    numbers: &mut Numbers,
    notes: &mut Notes,
) -> Result<Axis> {
    let (joint, at, angle) = value_of(s, map, p)?;
    let joint_name = map.names.get(&joint).cloned().unwrap_or_else(|| joint.to_string());
    let name = p.motor.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| joint_name.clone());
    let key = |field: &str| format!("axes[{i}].{field}");
    let (driven, pushed) = (drive_on(model, at).is_some(), motor_on(model, at));
    let source = match p.source {
        Some(DemandSource::Drive) | None if driven => DemandSource::Drive,
        Some(DemandSource::Motor) | None if pushed => DemandSource::Motor,
        Some(DemandSource::Drive) => {
            return Err(bad(CMD, format!("axis `{name}`: the run has no drive on value {} of joint `{joint_name}`", at.dof)));
        }
        Some(DemandSource::Motor) => {
            return Err(bad(CMD, format!("axis `{name}`: the run has no motor on value {} of joint `{joint_name}`", at.dof)));
        }
        None => {
            return Err(bad(
                CMD,
                format!(
                    "axis `{name}`: nothing drives value {} of joint `{joint_name}` in this run: give it a drive or a motor in `simulation`",
                    at.dof
                ),
            ));
        }
    };

    let m = &p.motor;
    let torque_constant = numbers.needed(&key("motor.torque_constant"), m.torque_constant)?;
    let back_emf_constant = numbers.needed(&key("motor.back_emf_constant"), m.back_emf_constant)?;
    let resistance = numbers.needed(&key("motor.resistance"), m.resistance)?;
    let inertia = m.rotor_inertia.map(|v| Numbers::checked(&key("motor.rotor_inertia"), v, true)).transpose()?;
    let rotor_inertia = match (inertia, p.load_includes_rotor_inertia) {
        (Some(_), None) => {
            numbers.missing.push(format!("`{}` (does the run already include the rotor's inertia?)", key("load_includes_rotor_inertia")));
            0.0
        }
        (Some(j), Some(false)) => j * KG_M2,
        (Some(_), Some(true)) => 0.0,
        (None, Some(false)) => {
            numbers.missing.push(format!("`{}` (the run doesn't include it)", key("motor.rotor_inertia")));
            0.0
        }
        (None, included) => {
            if included.is_none() {
                notes.assumptions.push(format!("motor `{name}`: no rotor inertia is given, so the torque that speeds the rotor up is not added"));
            }
            0.0
        }
    };
    if source == DemandSource::Motor && rotor_inertia > 0.0 {
        notes.assumptions.push(format!("motor `{name}`: the rotor's acceleration is taken from the speeds at neighbouring instants"));
    }

    let t = p.transmission.clone().unwrap_or_default();
    let turns = match (angle, t.ratio, t.lead) {
        (true, _, Some(_)) => {
            return Err(bad(CMD, format!("`{}` is for a length, and the value of joint `{joint_name}` is an angle", key("transmission.lead"))));
        }
        (false, Some(_), _) => {
            return Err(bad(
                CMD,
                format!("`{}` is for an angle, and the value of joint `{joint_name}` is a length: give `lead`", key("transmission.ratio")),
            ));
        }
        (true, ratio, None) => ratio.map_or(Ok(1.0), |r| Numbers::checked(&key("transmission.ratio"), r, false))?,
        // Radians of the motor per metre: a turn takes a lead of mm.
        (false, None, lead) => TAU / (numbers.needed(&key("transmission.lead"), lead)? * 1e-3),
    };
    let gearing = Gearing {
        ratio: if t.reversed == Some(true) { -turns } else { turns },
        efficiency: Numbers::share(&key("transmission.efficiency"), t.efficiency)?,
    };
    let c = p.converter.clone().unwrap_or_default();
    let converter = Converter {
        supply_voltage,
        max_duty: Numbers::share(&key("converter.max_duty"), c.max_duty)?,
        efficiency: Numbers::share(&key("converter.efficiency"), c.efficiency)?,
        standing_loss: c.standing_loss.map_or(Ok(0.0), |v| Numbers::checked(&key("converter.standing_loss"), v, true))?,
    };
    if p.transmission.is_none() {
        if angle {
            notes.assumptions.push(format!("motor `{name}`: direct drive without loss"));
        }
    } else if t.efficiency.is_none() {
        notes.assumptions.push(format!("motor `{name}`: the transmission has no loss (no efficiency is given)"));
    }
    if c.efficiency.is_none() {
        notes.assumptions.push(format!("motor `{name}`: the converter has no loss in proportion to its power (no efficiency is given)"));
    }
    if c.max_duty.is_none() {
        notes.assumptions.push(format!("motor `{name}`: the converter gives the motor the supply's full voltage"));
    }

    let motor = Motor {
        torque_constant,
        back_emf_constant,
        resistance,
        rotor_inertia,
        peak_current: Numbers::limit(&key("motor.peak_current"), m.peak_current)?,
        continuous_current: Numbers::limit(&key("motor.continuous_current"), m.continuous_current)?,
    };
    if motor.peak_current.is_none() {
        notes.unchecked.push(format!("motor `{name}`: its peak current (`{}` is not given)", key("motor.peak_current")));
    }
    if motor.continuous_current.is_none() {
        notes.unchecked.push(format!("motor `{name}`: its continuous current (`{}` is not given)", key("motor.continuous_current")));
    }
    let apart = (torque_constant - back_emf_constant).abs() / torque_constant.max(back_emf_constant);
    if m.torque_constant.is_some() && m.back_emf_constant.is_some() && apart > CONSTANTS_APART {
        notes.warnings.push(format!(
            "motor `{name}`: Kt = {torque_constant} N·m/A and Ke = {back_emf_constant} V·s/rad differ by {:.1} %, so the electrical power less the copper loss is not the shaft's power. In these units they are the same number for a DC motor: check the data sheet's units",
            apart * 100.0
        ));
    }
    let occurrence = m.occurrence.as_ref().map(|o| occurrence_id(s, Some(&Value::String(o.0.clone())), CMD)).transpose()?;
    Ok(Axis { name, joint, joint_name, at, angle, source, occurrence, motor, gearing, converter })
}

/// What a check says besides its numbers.
#[derive(Default)]
struct Notes {
    assumptions: Vec<String>,
    unchecked: Vec<String>,
    warnings: Vec<String>,
}

/// What the axis' joint value asks for at every instant, in SI units.
fn demands(axis: &Axis, model: &Model, times: &[f64], samples: &[dyn_::Sample]) -> Result<Vec<Demand>> {
    let lost = || bad(CMD, format!("the run has no values for joint `{}`", axis.joint_name));
    // The solver's mN·mm and rad, or mN and mm.
    let (effort_unit, value_unit) = if axis.angle { (1e-6, 1.0) } else { (1e-3, 1e-3) };
    let rates: Vec<f64> = samples
        .iter()
        .map(|s| s.joints.get(axis.at.joint).and_then(|j| j.rates.get(axis.at.dof)).map(|r| r * value_unit).ok_or_else(lost))
        .collect::<Result<_>>()?;
    let drive = match axis.source {
        DemandSource::Drive => Some(drive_on(model, axis.at).and_then(|k| model.drives.get(k).map(|d| (k, &d.motion))).ok_or_else(lost)?),
        DemandSource::Motor => None,
    };
    let accelerations = match &drive {
        // A drive imposes its profile's acceleration.
        Some((_, motion)) => times.iter().map(|t| motion.eval(*t).2 * value_unit).collect(),
        None => motor::derivative(times, &rates),
    };
    samples
        .iter()
        .zip(rates)
        .zip(accelerations)
        .map(|((s, rate), acceleration)| {
            let effort = match &drive {
                Some((k, _)) => s.drives.get(*k).copied().ok_or_else(lost)?,
                None => model
                    .forces
                    .iter()
                    .map(|f| match f {
                        Force::Motor { at, effort } if *at == axis.at => effort.eval(s.time).0,
                        _ => 0.0,
                    })
                    .sum(),
            };
            Ok(Demand { effort: effort * effort_unit, rate, acceleration })
        })
        .collect()
}

/// The largest size of `value` over the instants, with its sign; the first of equal ones.
fn peak<T>(times: &[f64], items: &[T], value: impl Fn(&T) -> f64) -> Peak {
    let mut out: Option<Peak> = None;
    for (t, item) in times.iter().zip(items) {
        let v = value(item);
        if out.is_none_or(|p| v.abs() > p.value.abs()) {
            out = Some(Peak { value: v, time_s: *t });
        }
    }
    out.unwrap_or_default()
}

/// The stretches where `limit` is passed: `excess` says by how much of it, `required` what it takes.
fn stretches<T>(
    times: &[f64],
    items: &[T],
    (limit, available): (MotorLimit, f64),
    excess: impl Fn(&T) -> f64,
    required: impl Fn(&T) -> f64,
) -> Vec<LimitInterval> {
    let excess: Vec<f64> = items.iter().map(excess).collect();
    motor::intervals(times, &excess)
        .into_iter()
        .filter_map(|i| {
            Some(LimitInterval {
                limit,
                start_s: i.start,
                end_s: i.end,
                first_sample: i.first,
                last_sample: i.last,
                worst_s: *times.get(i.worst)?,
                required: required(items.get(i.worst)?),
                available,
            })
        })
        .collect()
}

fn by_time(mut list: Vec<LimitInterval>) -> Vec<LimitInterval> {
    list.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    list
}

/// The stretches of a current past `limit`, if there is one.
fn over_current<T>(times: &[f64], items: &[T], limit: MotorLimit, most: Option<f64>, current: impl Fn(&T) -> f64 + Copy) -> Vec<LimitInterval> {
    most.map_or_else(Vec::new, |most| stretches(times, items, (limit, most), |i| current(i).abs() / most - 1.0, |i| current(i).abs()))
}

/// An axis' states over the run as its report.
fn axis_result(axis: &Axis, times: &[f64], demands: &[Demand], states: &[State], duty_period: f64) -> MotorAxisResult {
    let voltage = axis.converter.voltage();
    let sums = |f: fn(&State) -> f64| motor::integral(times, states.iter().map(f));
    let (driving, braking) = sums(|s| s.shaft_power);
    let (drawn, returned) = sums(|s| s.supply_power);
    let joint = motor::integral(times, demands.iter().map(|d| d.effort * d.rate));
    let copper = sums(|s| s.copper_loss).0;
    let rms_current = motor::rms(times, states.iter().map(|s| s.current), duty_period);
    let mut infeasible = stretches(times, states, (MotorLimit::Voltage, voltage), |s| s.voltage_excess(&axis.converter), |s| s.voltage.abs());
    infeasible.extend(over_current(times, states, MotorLimit::PeakCurrent, axis.motor.peak_current, |s| s.current));
    let infeasible = by_time(infeasible);
    // Per mm for a length, as the joint's own numbers are.
    let (value_unit, rate_unit) = if axis.angle { (1.0, 180.0 / std::f64::consts::PI) } else { (1e-3, 1e3) };
    let samples = times
        .iter()
        .zip(demands)
        .zip(states)
        .map(|((time, d), s)| MotorSample {
            time: *time,
            joint_effort: d.effort,
            joint_velocity: d.rate * rate_unit,
            speed_rad_s: s.speed,
            torque_nm: s.torque,
            available_torque_nm: s.available_torque,
            current_a: s.current,
            available_current_a: s.available_current,
            voltage_v: s.voltage,
            mechanical_power_w: s.shaft_power,
            copper_loss_w: s.copper_loss,
            converter_loss_w: s.supply_power - s.terminal_power,
            supply_power_w: s.supply_power,
        })
        .collect();
    MotorAxisResult {
        name: axis.name.clone(),
        joint: axis.joint,
        joint_name: axis.joint_name.clone(),
        index: axis.at.dof,
        angle: axis.angle,
        source: axis.source,
        shaft: MotorShaft {
            ratio: axis.gearing.ratio * value_unit,
            transmission_efficiency: axis.gearing.efficiency,
            converter_efficiency: axis.converter.efficiency,
            available_voltage_v: voltage,
            added_rotor_inertia_kg_mm2: axis.motor.rotor_inertia / KG_M2,
        },
        feasible: infeasible.is_empty(),
        within_continuous: axis.motor.continuous_current.map(|most| !motor::exceeds(rms_current / most - 1.0)),
        peak_torque_nm: peak(times, states, |s| s.torque),
        peak_speed_rad_s: peak(times, states, |s| s.speed),
        peak_current_a: peak(times, states, |s| s.current),
        peak_voltage_v: peak(times, states, |s| s.voltage),
        peak_mechanical_power_w: peak(times, states, |s| s.shaft_power),
        rms_torque_nm: motor::rms(times, states.iter().map(|s| s.torque), duty_period),
        rms_current_a: rms_current,
        energy: MotorEnergy {
            joint_work_j: joint.0 - joint.1,
            driving_work_j: driving,
            braking_work_j: braking,
            copper_loss_j: copper,
            converter_loss_j: sums(|s| s.supply_power - s.terminal_power).0,
            drawn_j: drawn,
            returned_j: returned,
        },
        heat: MotorHeat {
            motor: axis.name.clone(),
            occurrence: axis.occurrence,
            duty_period_s: duty_period,
            average_loss_w: copper / duty_period,
            peak_loss_w: peak(times, states, |s| s.copper_loss).value,
            energy_j: copper,
        },
        infeasible,
        overloads: over_current(times, states, MotorLimit::ContinuousCurrent, axis.motor.continuous_current, |s| s.current),
        samples,
    }
}

/// Says from when to when no current at all is possible in the direction asked for, if ever.
fn no_current(axis: &Axis, times: &[f64], states: &[State]) -> Option<String> {
    let mut none = times.iter().zip(states).filter(|(_, s)| s.available_current.is_none()).map(|(t, _)| *t);
    let first = none.next()?;
    let when = none.next_back().map_or_else(|| format!("at {first} s"), |last| format!("between {first} s and {last} s"));
    Some(format!(
        "motor `{}`: {when} it turns too fast for its voltage: no current in the direction asked for keeps both the voltage and the peak current, so it has no available torque there",
        axis.name
    ))
}

/// The limits of the supply, checked.
struct Supply {
    voltage: f64,
    peak_current: Option<f64>,
    continuous_current: Option<f64>,
    accepts: Option<bool>,
}

fn supply_of(p: &SupplyParam, numbers: &mut Numbers, notes: &mut Notes) -> Result<Supply> {
    let supply = Supply {
        voltage: numbers.needed("supply.voltage", p.voltage)?,
        peak_current: Numbers::limit("supply.peak_current", p.peak_current)?,
        continuous_current: Numbers::limit("supply.continuous_current", p.continuous_current)?,
        accepts: p.accepts_regeneration,
    };
    for (given, what, key) in
        [(supply.peak_current, "peak", "supply.peak_current"), (supply.continuous_current, "continuous", "supply.continuous_current")]
    {
        if given.is_none() {
            notes.unchecked.push(format!("the supply's {what} current (`{key}` is not given)"));
        }
    }
    Ok(supply)
}

fn supply_result(supply: &Supply, times: &[f64], states: &[Vec<State>], duty_period: f64, notes: &mut Notes) -> SupplyResult {
    let sums: Vec<SupplyState> = (0..times.len())
        .map(|i| {
            motor::supply_state(supply.voltage, supply.accepts == Some(true), states.iter().filter_map(|axis| axis.get(i)).map(|s| s.supply_power))
        })
        .collect();
    let (drawn, back) = motor::integral(times, sums.iter().map(|s| s.power));
    // The signed power is integrated: cut off at 0 first, a change of sign between two instants
    // would count as fed back over the whole step.
    let takes = supply.accepts == Some(true);
    let (returned, rejected) = if takes { (back, 0.0) } else { (0.0, back) };
    // What the axes feed back, less what is left of it once the others are served.
    let fed_back: f64 = states.iter().map(|axis| motor::integral(times, axis.iter().map(|s| s.supply_power)).1).sum();
    let regeneration = if takes { Vec::new() } else { stretches(times, &sums, (MotorLimit::Regeneration, 0.0), |s| -s.power, |s| s.rejected) };
    if supply.accepts.is_none() && !regeneration.is_empty() {
        notes.unchecked.push(
            "whether the supply takes back the power the axes return (`supply.accepts_regeneration` is not given): it is counted as not taken"
                .to_string(),
        );
    }
    if supply.accepts == Some(false) && !regeneration.is_empty() {
        notes.warnings.push(format!(
            "the axes return {rejected:.4} J that no axis uses and the supply doesn't take: a braking resistor or a capacitor has to, or the supply's voltage rises"
        ));
    }
    let rms_current = motor::rms(times, sums.iter().map(|s| s.current), duty_period);
    // The limits are of what it gives; what it takes back has none here.
    let over = |limit, most: Option<f64>| {
        let given = |s: &SupplyState| s.power / supply.voltage;
        most.map_or_else(Vec::new, |most| stretches(times, &sums, (limit, most), |s| given(s) / most - 1.0, given))
    };
    let infeasible = over(MotorLimit::PeakCurrent, supply.peak_current);
    SupplyResult {
        voltage_v: supply.voltage,
        feasible: infeasible.is_empty(),
        within_continuous: supply.continuous_current.map(|most| !motor::exceeds(rms_current / most - 1.0)),
        peak_current_a: peak(times, &sums, |s| s.current),
        rms_current_a: rms_current,
        peak_power_w: peak(times, &sums, |s| s.power),
        drawn_j: drawn,
        returned_j: returned,
        rejected_j: rejected,
        shared_j: (fed_back - back).max(0.0),
        infeasible,
        overloads: over(MotorLimit::ContinuousCurrent, supply.continuous_current),
        regeneration,
        samples: times
            .iter()
            .zip(&sums)
            .map(|(t, s)| SupplySample { time: *t, power_w: s.power, current_a: s.current, rejected_w: s.rejected })
            .collect(),
    }
}

/// The supply's name among the motors'.
const SUPPLY: &str = "supply";

/// The first line of a CSV file; `motor` is [`SUPPLY`] on the supply's rows, which leave the
/// motor's own columns empty.
const CSV_HEADER: &str = "time_s,motor,joint_effort,joint_velocity,speed_rad_s,torque_nm,available_torque_nm,current_a,available_current_a,voltage_v,mechanical_power_w,copper_loss_w,converter_loss_w,supply_power_w,rejected_w";

/// The check as CSV text: the instants of one axis together, then those of the supply.
fn csv(result: &MotorCheckResult) -> String {
    let mut out = format!("{CSV_HEADER}\n");
    let or_empty = |v: Option<f64>| v.map(|v| v.to_string()).unwrap_or_default();
    for axis in &result.axes {
        let name = load_case::field(&axis.name);
        for s in &axis.samples {
            let _ = writeln!(
                out,
                "{},{name},{},{},{},{},{},{},{},{},{},{},{},{},",
                s.time,
                s.joint_effort,
                s.joint_velocity,
                s.speed_rad_s,
                s.torque_nm,
                or_empty(s.available_torque_nm),
                s.current_a,
                or_empty(s.available_current_a),
                s.voltage_v,
                s.mechanical_power_w,
                s.copper_loss_w,
                s.converter_loss_w,
                s.supply_power_w
            );
        }
    }
    for s in &result.supply.samples {
        let _ = writeln!(out, "{},{SUPPLY},,,,,,{},,{},,,,{},{}", s.time, s.current_a, result.supply.voltage_v, s.power_w, s.rejected_w);
    }
    out
}

/// Warnings for the drives and motors of the run that no axis stands for: the supply's sum is without them.
fn left_out(model: &Model, map: &Mapping, taken: &BTreeSet<(usize, usize)>) -> Vec<String> {
    let motors = model.forces.iter().filter_map(|f| match f {
        Force::Motor { at, .. } => Some(*at),
        _ => None,
    });
    let others: BTreeSet<(usize, usize)> =
        model.drives.iter().map(|d| d.at).chain(motors).map(|at| (at.joint, at.dof)).filter(|at| !taken.contains(at)).collect();
    others
        .into_iter()
        .filter_map(|(joint, dof)| {
            let (id, _) = map.joints.get(joint)?;
            let name = map.names.get(id)?;
            Some(format!("the run also drives value {dof} of joint `{name}`, which no axis of the check stands for: the supply's load leaves it out"))
        })
        .collect()
}

/// Refuses two motors of one name, and one named as the supply is: the reply and the file's
/// `motor` column tell them apart by name only.
fn named_apart(axes: &[Axis]) -> Result<()> {
    let mut names = std::collections::BTreeMap::new();
    for (i, axis) in axes.iter().enumerate() {
        let name = &axis.name;
        if name == SUPPLY {
            return Err(bad(CMD, format!("`axes[{i}]`: a motor can't be named `{SUPPLY}`, as the supply is: give it another `motor.name`")));
        }
        if let Some(other) = names.insert(name, i) {
            return Err(bad(CMD, format!("`axes[{other}]` and `axes[{i}]` are both named `{name}`: give each a `motor.name` of its own")));
        }
    }
    Ok(())
}

/// The earliest stretch that voltage or a peak current makes impossible.
fn first_infeasible(axes: &[MotorAxisResult], supply: &SupplyResult) -> Option<FirstInfeasible> {
    let of_axes = axes
        .iter()
        .enumerate()
        .flat_map(|(i, a)| a.infeasible.first().map(|v| FirstInfeasible { axis: Some(i), name: a.name.clone(), interval: v.clone() }));
    let of_supply = supply.infeasible.first().map(|v| FirstInfeasible { axis: None, name: SUPPLY.to_string(), interval: v.clone() });
    of_axes.chain(of_supply).min_by(|a, b| a.interval.start_s.total_cmp(&b.interval.start_s))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: MotorCheckParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let sim = &params.simulation;
    for (given, key) in [
        (sim.output_path.is_some(), "output_path"),
        (sim.summary_only.is_some(), "summary_only"),
        (sim.include_reactions.is_some(), "include_reactions"),
    ] {
        if given {
            return Err(bad(CMD, format!("`simulation.{key}` is not accepted here: a motor check has its own `output_path` and results")));
        }
    }
    let (settings, duration, gravity) = load_case::settings_of(sim).map_err(rebrand)?;
    if params.axes.is_empty() || params.axes.len() > MAX_AXES {
        return Err(bad(CMD, format!("`axes` takes 1 to {MAX_AXES} axes")));
    }
    let duty_period = match params.duty_period {
        None => duration,
        Some(v) if v.is_finite() && v >= duration && v < MAX_INPUT => v,
        Some(_) => return Err(bad(CMD, format!("`duty_period` must be at least the run's duration ({duration} s)"))),
    };
    let instants = (duration / settings.output_interval).ceil() + 1.0;
    // The solver's numbers per joint count too.
    if !(instants * (params.axes.len() * 13 + 4) as f64 <= MAX_OUTPUT as f64) {
        return Err(bad(CMD, format!("the check would hold more than {MAX_OUTPUT} numbers: take a longer `simulation.output_interval`")));
    }
    // A file the check is also written to, looked at before the run is spent.
    let output = match params.output_path.as_deref() {
        None if params.format.is_some() => return Err(bad(CMD, "`format` is for `output_path`: give a file to write")),
        None => None,
        Some(path) if path.trim().is_empty() || path.len() >= 4096 => return Err(bad(CMD, "`output_path` must be a file path")),
        Some(path) => {
            solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
            let format = params.format.unwrap_or(if path.to_lowercase().ends_with(".csv") { ExportFormat::Csv } else { ExportFormat::Json });
            Some((path.to_string(), format))
        }
    };

    let (mut model, map) = model_of(s, gravity).map_err(rebrand)?;
    let run_inputs = inputs::apply(s, sim, &map, duration, &mut model).map_err(rebrand)?;
    let stops = super::limits::apply(s, sim, &map, &mut model).map_err(rebrand)?;

    // Every input is read before the run, so that one call names all that is missing.
    let (mut numbers, mut notes) = (Numbers::default(), Notes::default());
    let supply = supply_of(&params.supply, &mut numbers, &mut notes)?;
    let axes: Vec<Axis> = params
        .axes
        .iter()
        .enumerate()
        .map(|axis| axis_of(s, (&model, &map), axis, supply.voltage, &mut numbers, &mut notes))
        .collect::<Result<_>>()?;
    let mut taken = BTreeSet::new();
    for axis in &axes {
        if !taken.insert((axis.at.joint, axis.at.dof)) {
            return Err(bad(CMD, format!("two axes are on value {} of joint `{}`", axis.at.dof, axis.joint_name)));
        }
    }
    named_apart(&axes)?;
    if !numbers.missing.is_empty() {
        return Err(bad(CMD, format!("the check needs {}", numbers.missing.join(", "))));
    }

    let (traj, torn) = inputs::solve(&model, &settings, &map, &run_inputs, sim.require_closure).map_err(rebrand)?;
    if let Some(torn) = torn {
        return Err(bad(CMD, format!("the run is not valid, so its loads can't be checked: {torn}")));
    }
    let mut warnings = map.warnings.clone();
    warnings.extend(run_inputs.warnings.iter().cloned());
    warnings.extend(stops.warnings.iter().cloned());
    warnings.extend(left_out(&model, &map, &taken));

    let times: Vec<f64> = traj.samples.iter().map(|s| s.time).collect();
    let mut states: Vec<Vec<State>> = Vec::with_capacity(axes.len());
    let mut reports: Vec<MotorAxisResult> = Vec::with_capacity(axes.len());
    for axis in &axes {
        let asked = demands(axis, &model, &times, &traj.samples)?;
        let of: Vec<State> = asked.iter().map(|d| motor::state(&axis.motor, &axis.gearing, &axis.converter, d)).collect();
        if !of.iter().all(|s| s.supply_power.is_finite() && s.voltage.is_finite()) {
            return Err(bad(CMD, format!("motor `{}`: its numbers give no finite power", axis.name)));
        }
        warnings.extend(no_current(axis, &times, &of));
        reports.push(axis_result(axis, &times, &asked, &of, duty_period));
        states.push(of);
    }
    let supply = supply_result(&supply, &times, &states, duty_period, &mut notes);
    warnings.extend(notes.warnings);
    let feasible = supply.feasible && reports.iter().all(|a| a.feasible);
    if !feasible {
        warnings.push(
            "the run keeps the motion asked for: where a motor or the supply falls short, the real motion differs, and only a new run with what is available shows it"
                .to_string(),
        );
    }
    let judged: Vec<bool> = reports.iter().map(|a| a.within_continuous).chain([supply.within_continuous]).flatten().collect();
    let mut result = MotorCheckResult {
        feasible,
        within_continuous: (!judged.is_empty()).then(|| judged.iter().all(|ok| *ok)),
        first_infeasible: first_infeasible(&reports, &supply),
        duration_s: duration,
        duty_period_s: duty_period,
        instants: times.len(),
        axes: reports,
        supply,
        assumptions: notes.assumptions,
        unchecked: notes.unchecked,
        warnings,
        param_warnings: Vec::new(),
        output_path: None,
    };
    if let Some((path, format)) = output {
        let text = match format {
            ExportFormat::Json => serde_json::to_string_pretty(&result).map_err(|e| EngineError::Other(e.to_string()))?,
            ExportFormat::Csv => csv(&result),
        };
        solidcraft_io::write_atomic(Path::new(&path), text.as_bytes(), false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        result.output_path = Some(path);
    }
    if params.include_samples != Some(true) {
        result.axes.iter_mut().for_each(|a| a.samples.clear());
        result.supply.samples.clear();
    }
    serde_json::to_value(result).map_err(|e| EngineError::Other(e.to_string()))
}
