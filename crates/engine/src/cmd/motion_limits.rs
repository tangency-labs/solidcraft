//! What `motion.simulate` adds at joint limits (#24243), on top of the rigid stops `model_of` puts
//! at every saved limit (#9719): compliant end-stops in their place when `end_stops` gives a
//! stiffness (one-sided spring-dampers of the solver), end-of-stroke dampers that start a stroke
//! before a limit, and the report of what the solver recorded of each impact, on a stop or one
//! of these, with warnings for the dampers that take more energy than they can.
//!
//! Units. The solver works in mm, kg, s and radians (forces in mN, torques in mN·mm). The command
//! takes and reports the design's: degrees for angular values and mm for linear ones, N, N·m,
//! N/mm, N·m/rad and J. This file converts, exactly, and does nothing else with the numbers.

use std::collections::BTreeSet;
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_doc::joints::JointKind;
use solidcraft_dynamics as dyn_;
use solidcraft_dynamics::{Coord, DamperForce, Force, Model, StopLaw};

use super::{CMD, Mapping};
use crate::cmd::joints::joint_id;
use crate::params::bad;
use crate::schema::IdOrName;
use crate::schema::motion_end_stops::{DamperModelParam, DamperParam, EndStopsParam, ImpactElement, ImpactReport, LimitBound};
use crate::schema::motion_simulate::{IntegratorParam, SimulateParams};
use crate::{Result, Session};

/// mN·mm in an N·m, and mN in an N.
const TORQUE_TO_SOLVER: f64 = 1e6;
const FORCE_TO_SOLVER: f64 = 1e3;
/// Limits closer than this (rad or mm) are one value: there is no travel for a damper.
const ZERO_WIDTH: f64 = 1e-9;
/// A value starting this far (rad or mm) past a limit is reported.
const START_TOLERANCE: f64 = 1e-6;
/// Impacts listed in the reply at most (the energy totals count them all).
const MAX_REPORTED: usize = 1000;
/// Points a damper's table takes at most.
const MAX_TABLE_POINTS: usize = 10_000;

/// What each end-stop element the solver was given stands for, in the order they were added.
pub(super) struct Stops {
    meta: Vec<Meta>,
    /// What the run did with the limits and dampers it was given.
    pub(super) warnings: Vec<String>,
}

impl Stops {
    /// Whether the solver has any end-stop element (their energies are then reported).
    pub(super) fn any(&self) -> bool {
        !self.meta.is_empty()
    }
}

struct Meta {
    joint: u64,
    name: String,
    index: usize,
    bound: LimitBound,
    angle: bool,
    element: ImpactElement,
    /// A damper's energy capacities, J.
    per_impact_j: Option<f64>,
    per_hour_j: Option<f64>,
}

impl Meta {
    fn describe(&self) -> String {
        let what = match self.element {
            ImpactElement::Damper => "the damper",
            ImpactElement::EndStop | ImpactElement::CompliantStop => "the end-stop",
        };
        format!("{what} at the {} limit of value {} of joint `{}`", side(self.bound), self.index, self.name)
    }
}

fn side(bound: LimitBound) -> &'static str {
    match bound {
        LimitBound::Min => "min",
        LimitBound::Max => "max",
    }
}

fn solver_bound(bound: LimitBound) -> dyn_::Bound {
    match bound {
        LimitBound::Min => dyn_::Bound::Min,
        LimitBound::Max => dyn_::Bound::Max,
    }
}

fn design_bound(bound: dyn_::Bound) -> LimitBound {
    match bound {
        dyn_::Bound::Min => LimitBound::Min,
        dyn_::Bound::Max => LimitBound::Max,
    }
}

/// Degrees to radians for an angle, none for a length.
fn value_factor(angle: bool) -> f64 {
    if angle { PI / 180.0 } else { 1.0 }
}

/// N·m to mN·mm for a torque along an angle, N to mN for a force along a length.
fn effort_factor(angle: bool) -> f64 {
    if angle { TORQUE_TO_SOLVER } else { FORCE_TO_SOLVER }
}

/// `value` in the solver's units, which take numbers only below 1e12.
fn scaled(value: f64, angle: bool, field: &str, what: &str) -> Result<f64> {
    let v = value * effort_factor(angle);
    if v.is_finite() && v.abs() < 1e12 { Ok(v) } else { Err(bad(CMD, format!("{what}: `{field}` is too large"))) }
}

fn unit(angle: bool) -> &'static str {
    if angle { "deg" } else { "mm" }
}

fn name_of(map: &Mapping, id: u64) -> String {
    map.names.get(&id).cloned().unwrap_or_else(|| id.to_string())
}

/// How a limit was asked to stop the value, before it is checked.
#[derive(Clone, Copy, Default)]
struct Raw {
    stiffness: Option<f64>,
    damping: Option<f64>,
}

/// How one limit stops the value, in the design's units.
#[derive(Clone, Copy)]
enum Choice {
    /// The rigid stop `model_of` put there.
    Rigid,
    Compliant {
        stiffness: f64,
        damping: f64,
    },
}

/// How `own` asks a limit to stop the value, falling back on `top` for what it leaves out.
fn resolve(top: &Raw, own: &Raw, what: &str) -> Result<Choice> {
    let (stiffness, damping) = (own.stiffness.or(top.stiffness), own.damping.or(top.damping));
    if let Some(stiffness) = stiffness {
        if !(stiffness.is_finite() && stiffness > 0.0 && stiffness < 1e12) {
            return Err(bad(CMD, format!("{what}: `stiffness` must be a number above 0 and below 1e12")));
        }
        let damping = damping.unwrap_or(0.0);
        if !(damping.is_finite() && (0.0..1e12).contains(&damping)) {
            return Err(bad(CMD, format!("{what}: `damping` must be 0 or more and below 1e12")));
        }
        return Ok(Choice::Compliant { stiffness, damping });
    }
    if damping.is_some() {
        return Err(bad(CMD, format!("{what}: `damping` goes with a `stiffness` (a rigid stop has none)")));
    }
    Ok(Choice::Rigid)
}

/// Where a joint value named in the parameters is among the simulated joints.
fn locate(s: &Session, map: &Mapping, joint: &IdOrName, index: Option<usize>, what: &str) -> Result<(usize, u64, JointKind, usize)> {
    let id = joint_id(s, Some(&Value::String(joint.0.clone())), CMD)?;
    let slot = map
        .joints
        .iter()
        .position(|(j, _)| *j == id)
        .ok_or_else(|| bad(CMD, format!("{what}: joint `{}` is not simulated (it must join two rigid groups, one of them moving)", joint.0)))?;
    let kind = map.joints.get(slot).map(|(_, kind)| *kind).ok_or_else(|| bad(CMD, format!("{what}: joint `{}` is not simulated", joint.0)))?;
    let index = index.unwrap_or(0);
    if index >= kind.dofs().len() {
        return Err(bad(CMD, format!("{what}: joint `{}` has no value {index}", joint.0)));
    }
    Ok((slot, id, kind, index))
}

/// The finite limits (radians or mm, lower first) of value `index` of joint `id`, if it has any.
fn limit_of(map: &Mapping, id: u64, index: usize) -> Option<(f64, f64)> {
    let (a, b) = map.limits.get(&id).and_then(|l| l.get(index)).copied().flatten()?;
    (a.is_finite() && b.is_finite()).then(|| (a.min(b), a.max(b)))
}

/// One entry of `end_stops.limits`, checked.
struct Override {
    id: u64,
    index: usize,
    bound: Option<LimitBound>,
    raw: Raw,
}

fn overrides(s: &Session, map: &Mapping, given: Option<&EndStopsParam>, top: &Raw) -> Result<Vec<Override>> {
    let mut out: Vec<Override> = Vec::new();
    for (n, o) in given.and_then(|g| g.limits.as_ref()).into_iter().flatten().enumerate() {
        let what = format!("`end_stops.limits[{n}]`");
        let (_, id, _, index) = locate(s, map, &o.joint, o.index, &what)?;
        let raw = Raw { stiffness: o.stiffness, damping: o.damping };
        resolve(top, &raw, &what)?;
        let ends: Vec<LimitBound> = o.bound.map_or_else(|| vec![LimitBound::Min, LimitBound::Max], |b| vec![b]);
        if limit_of(map, id, index).is_none() {
            return Err(bad(CMD, format!("{what}: value {index} of joint `{}` has no motion limit", o.joint.0)));
        }
        if out.iter().any(|p| p.id == id && p.index == index && (p.bound.is_none() || o.bound.is_none() || p.bound == o.bound)) {
            return Err(bad(CMD, format!("{what}: value {index} of joint `{}` already has an entry for {}", o.joint.0, ends_text(&ends))));
        }
        out.push(Override { id, index, bound: o.bound, raw });
    }
    Ok(out)
}

fn ends_text(ends: &[LimitBound]) -> String {
    ends.iter().map(|b| format!("its {} limit", side(*b))).collect::<Vec<_>>().join(" and ")
}

/// The value `index` of joint `id` is imposed by a drive or a motion link: no force element can
/// act on it (its rigid stops still hold a drive at a limit).
fn imposed(s: &Session, map: &Mapping, model: &Model, slot: usize, id: u64, index: usize) -> Option<&'static str> {
    if model.drives.iter().any(|d| d.at == Coord::new(slot, index)) {
        return Some("it is driven");
    }
    if map.links.iter().filter_map(|i| s.doc.assembly.links.get(*i)).any(|l| l.b == id && l.ib == index) {
        return Some("it follows a motion link");
    }
    None
}

/// Puts the compliant end-stops and the dampers `params` asks for in `model`, the compliant
/// end-stops in place of the rigid stops `model_of` put at the same limits.
pub(super) fn apply(s: &Session, params: &SimulateParams, map: &Mapping, model: &mut Model) -> Result<Stops> {
    let mut out = Stops { meta: Vec::new(), warnings: Vec::new() };
    let top = params.end_stops.as_ref().map_or_else(Raw::default, |e| Raw { stiffness: e.stiffness, damping: e.damping });
    resolve(&top, &Raw::default(), "`end_stops`")?;
    let entries = overrides(s, map, params.end_stops.as_ref(), &top)?;
    for (slot, (id, kind)) in map.joints.iter().enumerate() {
        let name = name_of(map, *id);
        for index in 0..kind.dofs().len() {
            let Some((lo, hi)) = limit_of(map, *id, index) else { continue };
            let angle = kind.is_angle(index);
            let what = format!("value {index} of joint `{name}`");
            let shown = |v: f64| if angle { v.to_degrees() } else { v };
            let start = map.initial_values.get(id).and_then(|v| v.get(index)).copied();
            let past = |bound: LimitBound| match bound {
                LimitBound::Min => start.map(|v| lo - v),
                LimitBound::Max => start.map(|v| v - hi),
            };
            let mut compliant = Vec::with_capacity(2);
            for bound in [LimitBound::Min, LimitBound::Max] {
                let own =
                    entries.iter().find(|o| o.id == *id && o.index == index && o.bound.is_none_or(|b| b == bound)).map(|o| o.raw).unwrap_or_default();
                if let Choice::Compliant { stiffness, damping } = resolve(&top, &own, &what)? {
                    compliant.push((bound, stiffness, damping));
                }
            }
            let rigid = compliant.is_empty() || imposed(s, map, model, slot, *id, index).is_some();
            if !compliant.is_empty()
                && let Some(why) = imposed(s, map, model, slot, *id, index)
            {
                out.warnings.push(format!("the limits of {what} stay rigid stops: {why}"));
            }
            if rigid {
                // The run starts on the limit a value starts past (the solver puts it there).
                for bound in [LimitBound::Min, LimitBound::Max] {
                    if let Some(p) = past(bound).filter(|p| *p > START_TOLERANCE) {
                        let limit = if bound == LimitBound::Min { lo } else { hi };
                        out.warnings.push(format!(
                            "{what} starts {:.6} {} past its {} limit of {:.6} {}: the run starts on the limit",
                            shown(p),
                            unit(angle),
                            side(bound),
                            shown(limit),
                            unit(angle)
                        ));
                    }
                }
                continue;
            }
            if compliant.len() < 2 {
                return Err(bad(
                    CMD,
                    format!(
                        "{what}: its two limits stop alike, both rigid or both compliant (give the `stiffness` for both, in `end_stops` or in an entry without `bound`)"
                    ),
                ));
            }
            // The compliant end-stops take the place of the rigid stop.
            let at = Coord::new(slot, index);
            model.stops.retain(|stop| stop.at != at);
            for (bound, stiffness, damping) in compliant {
                let position = if bound == LimitBound::Min { lo } else { hi };
                if let Some(p) = past(bound).filter(|p| *p > START_TOLERANCE) {
                    out.warnings.push(format!(
                        "{what} starts {:.6} {} past its {} limit of {:.6} {}: the compliant end-stop pushes it back from the start",
                        shown(p),
                        unit(angle),
                        side(bound),
                        shown(position),
                        unit(angle)
                    ));
                }
                let (stiffness, damping) = (scaled(stiffness, angle, "stiffness", &what)?, scaled(damping, angle, "damping", &what)?);
                model.forces.push(Force::EndStop {
                    at,
                    bound: solver_bound(bound),
                    position,
                    reference: angle.then_some(start).flatten(),
                    law: StopLaw::Compliant { stiffness, damping },
                });
                out.meta.push(Meta {
                    joint: *id,
                    name: name.clone(),
                    index,
                    bound,
                    angle,
                    element: ImpactElement::CompliantStop,
                    per_impact_j: None,
                    per_hour_j: None,
                });
            }
        }
    }
    dampers(s, params, map, model, &mut out)?;
    Ok(out)
}

/// What a damper's numbers become in the solver's units.
///
/// A table's force is switched on with the speed over `smoothing_speed`: at least 1 mm/s (1 deg/s
/// on an angle), and on a length, with explicit steps of `h` s, at least `F_max·h / (2·m)` for
/// the lightest moving group of `m` kg, which keeps the explicit step stable. (On an angle the
/// inertia is not known here, so the floor is all there is: a small step goes with a stiff table.)
fn damper_force(d: &DamperParam, angle: bool, what: &str, h: f64, m: f64) -> Result<DamperForce> {
    let table = d.table.as_ref();
    let model = d.model.unwrap_or(if table.is_some() { DamperModelParam::Table } else { DamperModelParam::Linear });
    match model {
        DamperModelParam::Linear | DamperModelParam::Quadratic => {
            if table.is_some() {
                return Err(bad(CMD, format!("{what}: `table` goes with the model \"table\"")));
            }
            let c = d.c.ok_or_else(|| bad(CMD, format!("{what}: the model needs a coefficient `c`")))?;
            if !(c.is_finite() && (0.0..1e12).contains(&c)) {
                return Err(bad(CMD, format!("{what}: `c` must be 0 or more and below 1e12")));
            }
            let c = scaled(c, angle, "c", what)?;
            Ok(if model == DamperModelParam::Linear { DamperForce::Linear { c } } else { DamperForce::Quadratic { c } })
        }
        DamperModelParam::Table => {
            if d.c.is_some() {
                return Err(bad(CMD, format!("{what}: `c` goes with the models \"linear\" and \"quadratic\", not with a `table`")));
            }
            let points = table.ok_or_else(|| bad(CMD, format!("{what}: the model \"table\" needs `table`: [[stroke, force], ...]")))?;
            if points.is_empty() || points.len() > MAX_TABLE_POINTS {
                return Err(bad(CMD, format!("{what}: `table` needs 1 to {MAX_TABLE_POINTS} points")));
            }
            let ordered = points.windows(2).all(|w| matches!((w.first(), w.get(1)), (Some(a), Some(b)) if b[0] > a[0]));
            if !ordered || !points.iter().all(|p| p[0].is_finite() && p[0] >= 0.0 && p[1].is_finite() && p[1] >= 0.0 && p[1] < 1e12) {
                return Err(bad(
                    CMD,
                    format!(
                        "{what}: `table` points are [stroke, force] with strokes of 0 or more, increasing, and forces of 0 or more and below 1e12"
                    ),
                ));
            }
            let mut solver = Vec::with_capacity(points.len());
            for p in points {
                solver.push((p[0] * value_factor(angle), scaled(p[1], angle, "table", what)?));
            }
            let peak = solver.iter().map(|p| p.1).fold(0.0, f64::max);
            let floor = value_factor(angle);
            let bound = if angle { 0.0 } else { peak * h / (2.0 * m) };
            Ok(DamperForce::Table { points: solver, smoothing_speed: floor.max(bound) })
        }
    }
}

/// The dampers `params` asks for, each starting a stroke before the limit it is at.
fn dampers(s: &Session, params: &SimulateParams, map: &Mapping, model: &mut Model, out: &mut Stops) -> Result<()> {
    let mut seen: BTreeSet<(u64, usize, bool)> = BTreeSet::new();
    // Each (joint, value)'s damper strokes so far, to see that two of them do not overlap.
    let mut strokes: Vec<(u64, usize, f64)> = Vec::new();
    // The step of a fixed-step run, and the lightest moving group: what a table damper's
    // smoothing speed needs to keep the explicit step stable.
    let step = if matches!(params.integrator, Some(IntegratorParam::Adaptive(_))) { 0.0 } else { params.step.unwrap_or(1e-3) };
    let lightest = map.groups.iter().map(|g| g.mass_kg).fold(f64::INFINITY, f64::min);
    for (n, d) in params.dampers.iter().flatten().enumerate() {
        let what = format!("`dampers[{n}]`");
        let (slot, id, kind, index) = locate(s, map, &d.joint, d.index, &what)?;
        if !matches!(kind, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical | JointKind::Planar) {
            return Err(bad(CMD, format!("{what}: a {kind:?} joint has no value a damper can act on")));
        }
        let angle = kind.is_angle(index);
        let name = name_of(map, id);
        let Some((lo, hi)) = limit_of(map, id, index) else {
            return Err(bad(
                CMD,
                format!("{what}: value {index} of joint `{name}` has no motion limits: a damper ends its stroke at a limit (joint.limits)"),
            ));
        };
        if hi - lo <= ZERO_WIDTH {
            return Err(bad(CMD, format!("{what}: the limits of value {index} of joint `{name}` are equal, so there is no travel for a damper")));
        }
        if !seen.insert((id, index, d.bound == LimitBound::Max)) {
            return Err(bad(CMD, format!("{what}: value {index} of joint `{name}` already has a damper at its {} limit", side(d.bound))));
        }
        if !(d.stroke.is_finite() && d.stroke > 0.0) {
            return Err(bad(CMD, format!("{what}: `stroke` must be a number above 0 ({})", unit(angle))));
        }
        let stroke = d.stroke * value_factor(angle);
        let width = hi - lo;
        let shown_width = if angle { width.to_degrees() } else { width };
        if stroke > width * (1.0 + 1e-9) {
            return Err(bad(
                CMD,
                format!(
                    "{what}: `stroke` {} {} is longer than the travel between the limits, {shown_width:.6} {}",
                    d.stroke,
                    unit(angle),
                    unit(angle)
                ),
            ));
        }
        if let Some((_, _, other)) = strokes.iter().find(|(j, i, _)| *j == id && *i == index)
            && stroke + other > width * (1.0 + 1e-9)
        {
            return Err(bad(
                CMD,
                format!(
                    "{what}: the strokes of the two dampers of value {index} of joint `{name}` overlap (together longer than {shown_width:.6} {})",
                    unit(angle)
                ),
            ));
        }
        for (field, v) in [("max_energy_per_impact_j", d.max_energy_per_impact_j), ("max_energy_per_hour_j", d.max_energy_per_hour_j)] {
            if let Some(v) = v
                && !(v.is_finite() && v > 0.0)
            {
                return Err(bad(CMD, format!("{what}: `{field}` must be a number of joules above 0")));
            }
        }
        let force = damper_force(d, angle, &what, step, lightest)?;
        let (return_stiffness, return_preload) = match &d.return_spring {
            None => (0.0, 0.0),
            Some(r) => {
                let preload = r.preload.unwrap_or(0.0);
                if !(r.stiffness.is_finite() && (0.0..1e12).contains(&r.stiffness)) || !(preload.is_finite() && (0.0..1e12).contains(&preload)) {
                    return Err(bad(CMD, format!("{what}: the `return_spring`'s stiffness and preload must each be 0 or more and below 1e12")));
                }
                (scaled(r.stiffness, angle, "return_spring.stiffness", &what)?, scaled(preload, angle, "return_spring.preload", &what)?)
            }
        };
        if let Some(why) = imposed(s, map, model, slot, id, index) {
            out.warnings.push(format!("the damper at the {} limit of value {index} of joint `{name}` is not applied: {why}", side(d.bound)));
            continue;
        }
        strokes.push((id, index, stroke));
        let start = map.initial_values.get(&id).and_then(|v| v.get(index)).copied();
        let position = match d.bound {
            LimitBound::Min => lo + stroke,
            LimitBound::Max => hi - stroke,
        };
        model.forces.push(Force::EndStop {
            at: Coord::new(slot, index),
            bound: solver_bound(d.bound),
            position,
            reference: angle.then_some(start).flatten(),
            law: StopLaw::Damper { stroke, force, return_stiffness, return_preload },
        });
        out.meta.push(Meta {
            joint: id,
            name,
            index,
            bound: d.bound,
            angle,
            element: ImpactElement::Damper,
            per_impact_j: d.max_energy_per_impact_j,
            per_hour_j: d.max_energy_per_hour_j,
        });
    }
    Ok(())
}

/// The solver's impacts in the design's units, and the warnings about them: dampers that took
/// more energy than they can in one impact or, extrapolated to an hour, in the simulated time, and
/// dampers that bottomed out. `model` is the model that ran: an impact on a rigid stop names it
/// by its place in `model.stops`.
///
/// `stop_energy` is what each end-stop element took out over the whole run (µJ): the per-hour
/// figure comes from it, so that impacts left out of the list or of the solver's record still
/// count.
pub(super) fn report(
    stops: &Stops,
    model: &Model,
    map: &Mapping,
    impacts: &[dyn_::Impact],
    stop_energy: &[f64],
    duration: f64,
) -> (Vec<ImpactReport>, Vec<String>) {
    let mut listed: Vec<ImpactReport> = Vec::new();
    let mut warnings = Vec::new();
    // Per element: the energy of all its impacts (J), the worst impact's (J, time), those over the capacity, those bottomed out.
    let mut totals: Vec<(f64, (f64, f64), usize, usize, usize)> = vec![(0.0, (0.0, 0.0), 0, 0, 0); stops.meta.len()];
    for hit in impacts {
        // What the impact was on: a rigid stop of the model, or an element added here.
        let (joint, index, angle, element) = match hit.on {
            dyn_::ImpactOn::Stop(k) => {
                let Some(stop) = model.stops.get(k) else { continue };
                let Some((id, kind)) = map.joints.get(stop.at.joint) else { continue };
                (*id, stop.at.dof, kind.is_angle(stop.at.dof), ImpactElement::EndStop)
            }
            dyn_::ImpactOn::EndStop(k) => {
                let Some(meta) = stops.meta.get(k) else { continue };
                (meta.joint, meta.index, meta.angle, meta.element)
            }
        };
        let (velocity, effort) = if angle { (1f64.to_degrees(), 1e-6) } else { (1.0, 1e-3) };
        let absorbed_j = hit.absorbed_energy * 1e-6;
        if let dyn_::ImpactOn::EndStop(k) = hit.on
            && let (Some(meta), Some(t)) = (stops.meta.get(k), totals.get_mut(k))
        {
            t.0 += absorbed_j;
            if absorbed_j > (t.1).0 {
                t.1 = (absorbed_j, hit.time);
            }
            t.2 += usize::from(meta.per_impact_j.is_some_and(|cap| absorbed_j > cap * (1.0 + 1e-9)));
            t.3 += usize::from(hit.bottomed_out);
            t.4 += 1;
        }
        if listed.len() < MAX_REPORTED {
            listed.push(ImpactReport {
                time: hit.time,
                joint,
                index,
                bound: design_bound(hit.bound),
                element,
                arrival_speed: hit.arrival_speed * velocity,
                peak_force: hit.peak_force.map(|f| f * effort),
                impulse: hit.impulse.map(|f| f * effort),
                absorbed_energy_j: absorbed_j,
                stroke_used: hit.stroke_used.map(|x| x * velocity),
                bottomed_out: (element == ImpactElement::Damper).then_some(hit.bottomed_out),
            });
        }
    }
    if impacts.len() >= dyn_::MAX_IMPACTS {
        warnings.push(format!(
            "at least {} impacts happened: the run records no more than that, and only the first {MAX_REPORTED} are listed in `impacts`; the energies count them all",
            impacts.len()
        ));
    } else if impacts.len() > MAX_REPORTED {
        warnings.push(format!("{} impacts happened: only the first {MAX_REPORTED} are listed in `impacts`", impacts.len()));
    }
    for (k, (meta, (recorded, (worst, when), over, bottomed, count))) in stops.meta.iter().zip(totals).enumerate() {
        let total = stop_energy.get(k).map_or(recorded, |e| e * 1e-6);
        if let Some(cap) = meta.per_impact_j
            && over > 0
        {
            warnings.push(format!(
                "{} absorbs up to {worst:.4} J in an impact (at t = {when:.4} s), above its capacity of {cap} J per impact; {over} of its {count} impacts exceed it",
                meta.describe()
            ));
        }
        if let Some(cap) = meta.per_hour_j {
            let hourly = total / duration * 3600.0;
            if hourly > cap * (1.0 + 1e-9) {
                warnings.push(format!(
                    "{} absorbed {total:.4} J in {duration} s of simulated time, {hourly:.2} J per hour if it goes on like that, above its capacity of {cap} J per hour",
                    meta.describe()
                ));
            }
        }
        if bottomed > 0 {
            warnings.push(format!(
                "{} bottomed out in {bottomed} of its {count} impacts: its stroke was used up and the stop behind it took the rest",
                meta.describe()
            ));
        }
    }
    (listed, warnings)
}
