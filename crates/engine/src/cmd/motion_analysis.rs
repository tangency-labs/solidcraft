//! Motion analysis: a study played sample by sample on a copy of the design, the way
//! `motion.play` places it (closed loops following on their branch). `motion.plot` answers the
//! joint values and a point's path with their velocities and accelerations; `motion.interference`
//! answers the pairs of parts that pass through each other along the way.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_doc::motion::MotionStudy;
use solidcraft_doc::{Document, FeatureKind, apply_point};

use super::contact_sweep::{ContactGeometry, Exclude, MemberKey, TOO_FINELY_MESHED};
use super::{drive_with_contact, joint_id, keyed, occurrences_with_root, path_world, study_index, traced_point, unmoved_joints, values_at};
use crate::cmd::joints::{active_joint_values, occurrence_id};
use crate::params::{bad, bool_, num};
use crate::schema::motion::PartPlace;
use crate::schema::motion_analysis::{
    CollidingPair, DeclaredPair, MotionInterference, MotionPlot, PlotSeries, PlottedPoint, StudyStop, UnbuiltCable,
};
use crate::schema::motion_play::UnmovedJoint;
use crate::{EngineError, Result, Session};

pub const PLOT_DOC: &str = "study: id|name; joints?: [id|name] (default: every joint that moves); occurrence? and point? (a point \
     of a part to follow, as motion.trace takes them); samples? (3…1000, default the study's steps + 1); duration?: seconds the \
     whole study takes, 0.001 or more (velocities and accelerations then per second, else per step) → step: [the study step of each sample], \
     time?: [s], joints: [{joint, name, index, dof, unit, value, velocity, acceleration, velocity_unit, acceleration_unit}] \
     (degrees for angles, mm for distances; angles unwrapped), point?: {occurrence, position: [[x,y,z]…], velocity, \
     acceleration (vectors), speed, acceleration_norm, unit, velocity_unit, acceleration_unit}, samples (taken), stopped_at, \
     stopped_by_loop, stopped_by_contact, unmoved?: [{joint, name, reason}] (keyed joints that can move nothing, as motion.play \
     names them). The study plays as motion.play plays it, each sample driven from the one before, on \
     a copy (the design is not changed); velocities and accelerations are finite differences between samples (central, \
     one-sided at the ends)";

pub const INTERFERENCE_DOC: &str = "study: id|name; occurrences?: [ids or names] (two or more, checked against each other; \
     default every occurrence), with against?: [ids or names] (check only against these) or \"*\" (against the rest of the design), \
     or contact_sets?: true (the pairs of the design's contact sets); exclude_pairs?: [[a, b]] (skip pairs by occurrence id or name, \
     including descendants, or placed body name; occurrences take precedence); samples? \
     (2…1000, default the study's steps + 1, at most 1000); budget_s?: seconds (above 0, at most 86400; default a fixed work budget): the \
     time the check may take instead, looked at between samples, for a mechanism such as a gear train that needs longer → intended?: [{a, b, reason}] (pairs of bodies declared intended, for the session or saved in the design with assembly.intended_contact.add: not checked, never a collision); collisions: [{a, b, first_step, last_step, steps: [[from, to]…] (the step ranges where they overlap), \
     volume_mm3 (the most volume they share at a sample, worked out exactly from the bodies), deepest_step (the first sample \
     sharing that volume), not_measured (null, or why the volume was not worked out at every sample they overlap, such as \
     a budget it ran past: then volume_mm3 and deepest_step are null, never an estimate), depth_mm (the greatest certified \
     lower bound on penetration at the checked samples; 0 where a face has no depth bound and the shared volume alone found \
     the overlap)}], clear (every sample checked and none collide; never while truncated; it says nothing of the steps between samples), \
     note? (when the samples are fewer than the study's steps + 1: how many poses the study is played at, so not every step is \
     checked), \
     pairs (checked), samples (taken), truncated (the work budget, or budget_s, ran out; checked_to: the last step checked), budget_s \
     (when given), stopped_at, \
     stopped_by_loop. The study plays as motion.play plays it but contact sets do not stop it, on a copy (the design is not \
     changed). Parts are tested at the samples only: one that passes wholly through another between two samples is missed";

/// Most samples a plot or an interference check takes: each is a solve.
const MAX_SAMPLES: usize = 1000;
/// Most joint values one plot answers.
const MAX_SERIES: usize = 256;
/// Most collision work over a whole study (see `ContactGeometry::hits`).
const MAX_WORK: usize = 500_000_000;
/// Longest time an interference check may be given (`budget_s`): a day, as `inspect.interference`.
pub(super) const MAX_BUDGET_S: f64 = 86_400.0;
/// Most pairs `exclude_pairs` may list.
const MAX_EXCLUDED: usize = 10_000;
/// Most colliding pairs whose overlap volume is worked out, and most body booleans that takes
/// over the whole study (one per pair of overlapping bodies at each sample a pair collides).
const MAX_VOLUMES: usize = 16;
const MAX_BOOLEANS: usize = 256;

/// How many samples `p` asks for (`min`…`MAX_SAMPLES`, default the study's steps + 1).
pub(in crate::cmd) fn samples(p: &Value, m: &MotionStudy, min: usize, cmd: &str) -> Result<usize> {
    if m.steps == 0 {
        return Err(bad(cmd, "the study has no steps"));
    }
    match p.get("samples") {
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && *n >= min as f64 && *n <= MAX_SAMPLES as f64)
            .map(|n| n.round() as usize)
            .ok_or_else(|| bad(cmd, format!("`samples` must be {min}…{MAX_SAMPLES}"))),
        None => Ok((m.steps as usize).saturating_add(1).clamp(min, MAX_SAMPLES)),
    }
}

/// The study step sample `k` of `n` is at.
fn step_of(m: &MotionStudy, k: usize, n: usize) -> f64 {
    f64::from(m.steps) * k as f64 / n.saturating_sub(1).max(1) as f64
}

/// Plays study `m` on a copy of the design in `n` samples, each driven from the one before (so
/// closed loops follow on their branch, as `motion.play` places them; contact sets stop it only
/// when `contact`). `each` sees the copy at every sample and answers whether to go on. Returns
/// where the motion stopped short (all `None` when it did not).
pub(in crate::cmd) fn play(
    s: &Session,
    raw: &MotionStudy,
    n: usize,
    contact: bool,
    cmd: &str,
    each: impl FnMut(&Session, usize, bool) -> Result<bool>,
) -> Result<Stopped> {
    play_rebuilding(s, raw, n, contact, false, cmd, each)
}

/// The exact study steps `motion.interference` evaluates: from `keyframes_only`, `step_stride`,
/// or `samples` (default: every step up to `MAX_SAMPLES`).
fn interference_steps(p: &Value, m: &MotionStudy, cmd: &str) -> Result<Vec<f64>> {
    let has_samples = p.get("samples").is_some_and(|v| !v.is_null());
    let stride = match p.get("step_stride") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n =
                v.as_u64().filter(|n| (1..=u64::from(u32::MAX)).contains(n)).ok_or_else(|| bad(cmd, "`step_stride` must be a whole number >= 1"))?;
            Some(n as u32)
        }
    };
    let keyframes_only = match p.get("keyframes_only") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`keyframes_only` must be true or false"))?,
    };
    let mode_count = usize::from(has_samples) + usize::from(stride.is_some()) + usize::from(keyframes_only);
    if mode_count > 1 {
        return Err(bad(cmd, "give at most one of `samples`, `step_stride`, or `keyframes_only`"));
    }
    if m.steps == 0 {
        return Err(bad(cmd, "the study has no steps"));
    }
    if keyframes_only {
        let max_step = f64::from(m.steps);
        let mut steps: Vec<f64> = vec![0.0, max_step];
        for track in &m.keys {
            for &(s, _) in &track.points {
                if s.is_finite() {
                    steps.push(s.clamp(0.0, max_step));
                }
            }
        }
        for c in &m.configs {
            steps.push(f64::from(c.step.min(m.steps)));
        }
        for mp in &m.params {
            steps.push(f64::from(mp.step.min(m.steps)));
        }
        steps.sort_by(f64::total_cmp);
        steps.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
        if steps.len() > MAX_SAMPLES {
            steps.truncate(MAX_SAMPLES);
            if let Some(last) = steps.last_mut() {
                *last = max_step;
            }
        }
        return Ok(steps);
    }
    if let Some(stride) = stride {
        let mut steps: Vec<f64> = Vec::new();
        let mut cur: u32 = 0;
        while cur < m.steps && steps.len() + 1 < MAX_SAMPLES {
            steps.push(f64::from(cur));
            cur = cur.saturating_add(stride);
        }
        steps.push(f64::from(m.steps));
        return Ok(steps);
    }
    let n = samples(p, m, 2, cmd)?;
    Ok((0..n).map(|k| step_of(m, k, n)).collect())
}

/// [`play`], with the copy's model rebuilt after each drive when `rebuild`: for a check that
/// reads a body whose shape follows the joints (a cable's), which moving its mesh does not place.
/// The rebuild solves no joints, so parts stand where the drive placed them.
pub(in crate::cmd) fn play_rebuilding(
    s: &Session,
    raw: &MotionStudy,
    n: usize,
    contact: bool,
    rebuild: bool,
    cmd: &str,
    each: impl FnMut(&Session, usize, bool) -> Result<bool>,
) -> Result<Stopped> {
    let steps: Vec<f64> = (0..n).map(|k| step_of(raw, k, n)).collect();
    play_rebuilding_at(s, raw, &steps, contact, rebuild, cmd, each)
}

/// Like [`play_rebuilding`], evaluating the explicit study `steps` in order.
fn play_rebuilding_at(
    s: &Session,
    raw: &MotionStudy,
    steps: &[f64],
    contact: bool,
    rebuild: bool,
    cmd: &str,
    mut each: impl FnMut(&Session, usize, bool) -> Result<bool>,
) -> Result<Stopped> {
    let mut t = s.scratch();
    // Played from where the parts are placed: moves only shown are not where joints are solved.
    t.clear_pending_moves();
    if !contact {
        t.doc_mut().assembly.contact_enabled = false;
    }
    let mut applier = super::StudyModelApplier::new(&t);
    let mut m = if raw.has_model_keys() { raw.clone() } else { super::resolve_study(&t, raw, cmd)? };
    let given = keyed(raw);
    let mut unmoved = Vec::new();
    for (k, &step) in steps.iter().enumerate() {
        let rebuilt = applier.apply(&mut t, raw, step, cmd)?;
        if rebuilt && !contact {
            t.doc_mut().assembly.contact_enabled = false;
        }
        if raw.has_model_keys() && (k == 0 || rebuilt) {
            m = super::resolve_study(&t, raw, cmd)?;
        }
        let want = values_at(&t, &m, step, cmd)?;
        let r = if want.is_empty() {
            Value::Null
        } else {
            let (r, sol) = drive_with_contact(&mut t, &want, &given)?;
            // The keyed joints that can move nothing, as `motion.play` names them.
            if k == 0 {
                unmoved = unmoved_joints(&t, &sol, &given);
            }
            r
        };
        if rebuild {
            t.evaluate_in_place();
        }
        let go = each(&t, k, rebuilt)?;
        let (by_loop, by_contact) = (r["stopped_by_loop"].as_object(), r["stopped_by_contact"].as_object());
        if by_loop.is_some() || by_contact.is_some() {
            return Ok(Stopped {
                stop: StudyStop { stopped_at: Some(k), stopped_by_loop: by_loop.cloned() },
                by_contact: by_contact.cloned(),
                unmoved,
            });
        }
        if !go {
            break;
        }
    }
    Ok(Stopped { stop: StudyStop { stopped_at: None, stopped_by_loop: None }, by_contact: None, unmoved })
}

/// Where [`play`] stopped short: the replies' `stopped_at` and `stopped_by_loop`, and the
/// contact that stopped it (which only a plot reports: interference plays without contact).
pub(in crate::cmd) struct Stopped {
    pub(in crate::cmd) stop: StudyStop,
    pub(in crate::cmd) by_contact: Option<Map<String, Value>>,
    /// The keyed joints that can move nothing, from the first sample.
    pub(in crate::cmd) unmoved: Vec<UnmovedJoint>,
}

/// The derivative of samples `v` spaced `h` apart: central differences inside, second-order
/// one-sided at the ends (a plain difference with two samples, 0 with one).
fn derivative(v: &[f64], h: f64) -> Vec<f64> {
    let n = v.len();
    let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
    (0..n)
        .map(|k| match n {
            0 | 1 => 0.0,
            2 => (at(1) - at(0)) / h,
            _ if k == 0 => (-3.0 * at(0) + 4.0 * at(1) - at(2)) / (2.0 * h),
            _ if k + 1 == n => (3.0 * at(k) - 4.0 * at(k - 1) + at(k - 2)) / (2.0 * h),
            _ => (at(k + 1) - at(k - 1)) / (2.0 * h),
        })
        .collect()
}

/// The second derivative of samples `v` spaced `h` apart: central differences inside,
/// second-order one-sided at the ends (the one difference there is with three samples, 0 with
/// fewer).
fn second_derivative(v: &[f64], h: f64) -> Vec<f64> {
    let n = v.len();
    let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
    let h2 = h * h;
    (0..n)
        .map(|k| match n {
            0..=2 => 0.0,
            3 => (at(0) - 2.0 * at(1) + at(2)) / h2,
            _ if k == 0 => (2.0 * at(0) - 5.0 * at(1) + 4.0 * at(2) - at(3)) / h2,
            _ if k + 1 == n => (2.0 * at(k) - 5.0 * at(k - 1) + 4.0 * at(k - 2) - at(k - 3)) / h2,
            _ => (at(k + 1) - 2.0 * at(k) + at(k - 1)) / h2,
        })
        .collect()
}

/// Angles in degrees made continuous: a jump of more than half a turn between samples is taken
/// as the angle going round (half a turn exactly is a real step).
fn unwrap_degrees(v: &mut [f64]) {
    let (mut turns, mut prev) = (0.0, None::<f64>);
    for x in v.iter_mut() {
        let raw = *x;
        if let Some(p) = prev
            && (raw - p).abs() > 180.0
        {
            turns -= 360.0 * ((raw - p) / 360.0).round();
        }
        prev = Some(raw);
        *x = raw + turns;
    }
}

/// The joint values a plot follows: (joint id, value index).
fn plotted(s: &Session, p: &Value, cmd: &str) -> Result<Vec<(u64, usize)>> {
    let active = s.doc.active_assembly();
    let joints = &active.assembly.joints;
    let ids: Vec<u64> = match p.get("joints") {
        None | Some(Value::Null) => joints.iter().filter(|j| !j.suppressed).map(|j| j.id).collect(),
        Some(Value::Array(list)) if list.len() <= MAX_SERIES => list.iter().map(|v| joint_id(s, Some(v), cmd)).collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, format!("`joints` must list at most {MAX_SERIES} joints"))),
    };
    let mut out = Vec::new();
    for id in ids {
        let dofs = joints.iter().find(|j| j.id == id).map_or(0, |j| j.kind.dofs().len());
        for i in 0..dofs {
            if !out.contains(&(id, i)) {
                out.push((id, i));
            }
        }
    }
    if out.len() > MAX_SERIES {
        return Err(bad(cmd, format!("more than {MAX_SERIES} joint values: list the `joints` to plot")));
    }
    Ok(out)
}

pub(super) fn plot(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.plot";
    let m = s.doc.assembly.studies.get(study_index(s, p, cmd)?).cloned().ok_or_else(|| bad(cmd, "study"))?;
    let m = if m.has_model_keys() { m } else { super::resolve_study(s, &m, cmd)? };
    let n = samples(p, &m, 3, cmd)?;
    let duration = match p.get("duration") {
        None | Some(Value::Null) => None,
        Some(v) => {
            // At least a millisecond: shorter sample spacings square to nothing.
            Some(v.as_f64().filter(|d| (1e-3..=1e9).contains(d)).ok_or_else(|| bad(cmd, "`duration` must be seconds, 0.001 or more"))?)
        }
    };
    let series = plotted(s, p, cmd)?;
    let given = keyed(&m);
    let point = if p.get("point").is_some() || p.get("occurrence").is_some() { Some(traced_point(s, p, cmd)?) } else { None };
    let mut values: Vec<Vec<f64>> = vec![Vec::new(); series.len()];
    let mut path: Vec<Vec3> = Vec::new();
    let mut taken = 0;
    let stop = play(s, &m, n, true, cmd, |t, _, _| {
        taken += 1;
        let now = active_joint_values(&t.doc);
        for ((id, i), out) in series.iter().zip(values.iter_mut()) {
            out.push(now.get(id).and_then(|q| q.get(*i)).copied().unwrap_or(0.0));
        }
        if let Some((occ, local)) = &point {
            path.push(apply_point(&path_world(t, occ, cmd)?, *local));
        }
        Ok(true)
    })?;
    // Sample spacing in steps, or in seconds when the study has a duration.
    let seconds_per_step = duration.map(|d| d / f64::from(m.steps));
    let h = f64::from(m.steps) / (n - 1) as f64 * seconds_per_step.unwrap_or(1.0);
    let per = if duration.is_some() { "s" } else { "step" };
    let step: Vec<f64> = (0..taken).map(|k| step_of(&m, k, n)).collect();
    let time = seconds_per_step.map(|sps| step.iter().map(|st| st * sps).collect());
    let joints_out: Vec<PlotSeries> = series
        .iter()
        .zip(values.iter_mut())
        .map(|((id, i), v)| {
            let j = s.doc.assembly.joints.iter().find(|j| j.id == *id);
            let angle = j.is_some_and(|j| j.kind.is_angle(*i));
            let unit = if angle { "deg" } else { "mm" };
            if angle {
                v.iter_mut().for_each(|x| *x = x.to_degrees());
                // Keyed values are as the study sets them, and values beyond half a turn
                // (through motion links) already run on; a loop can hand back a follower's
                // angle within half a turn, a turn round.
                if !given.contains(&(*id, *i)) && v.iter().all(|x| x.abs() <= 180.0 + 1e-9) {
                    unwrap_degrees(v);
                }
            }
            PlotSeries {
                joint: *id,
                name: j.map(|j| j.name.clone()),
                index: *i,
                dof: j.and_then(|j| j.kind.dofs().get(*i).copied()),
                unit,
                velocity_unit: format!("{unit}/{per}"),
                acceleration_unit: format!("{unit}/{per}²"),
                velocity: derivative(v, h),
                acceleration: second_derivative(v, h),
                value: std::mem::take(v),
            }
        })
        .collect();
    let followed = point.as_ref().map(|(occ, _)| {
        let axis = |c: usize| -> Vec<f64> { path.iter().map(|q| [q.x, q.y, q.z].get(c).copied().unwrap_or(0.0)).collect() };
        let d: Vec<(Vec<f64>, Vec<f64>)> = (0..3).map(|c| (derivative(&axis(c), h), second_derivative(&axis(c), h))).collect();
        let vec_at = |k: usize, second: bool| -> Vec3 {
            let c = |i: usize| d.get(i).and_then(|(v, a)| if second { a.get(k) } else { v.get(k) }).copied().unwrap_or(0.0);
            Vec3::new(c(0), c(1), c(2))
        };
        let (vel, acc): (Vec<Vec3>, Vec<Vec3>) = (0..path.len()).map(|k| (vec_at(k, false), vec_at(k, true))).unzip();
        let xyz = |list: &[Vec3]| -> Vec<[f64; 3]> { list.iter().map(|v| [v.x, v.y, v.z]).collect() };
        let name = s.doc.occurrences.iter().find(|o| Some(&o.id) == occ.last()).map_or_else(|| "root".to_string(), |o| o.name.clone());
        PlottedPoint {
            occurrence: name,
            unit: "mm",
            velocity_unit: format!("mm/{per}"),
            acceleration_unit: format!("mm/{per}²"),
            position: xyz(&path),
            velocity: xyz(&vel),
            acceleration: xyz(&acc),
            speed: vel.iter().map(|v| v.len()).collect(),
            acceleration_norm: acc.iter().map(|v| v.len()).collect(),
        }
    });
    let reply = MotionPlot {
        study: m.name,
        steps: m.steps,
        samples: taken,
        step,
        time,
        joints: joints_out,
        point: followed,
        stop: stop.stop,
        stopped_by_contact: stop.by_contact,
        unmoved: stop.unmoved,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// One pair of parts that collides along a study.
struct Collision {
    names: (String, String),
    /// The samples where they overlap, in order.
    samples: Vec<usize>,
    /// The greatest certified sampled lower bound on penetration depth (0 where only the shared
    /// volume found the overlap).
    depth: f64,
    /// The most exact shared volume and the first sample sharing it, or why it is not measured
    /// (a sample's volume was not worked out).
    most_volume: std::result::Result<(f64, usize), String>,
}

impl Collision {
    /// Takes the exact shared volume at sample `k`, or why it was not worked out. A volume
    /// larger by no more than the booleans' rounding is a tie, which keeps the earlier sample.
    fn take_volume(&mut self, k: usize, volume: std::result::Result<f64, String>) {
        if let Ok((best, at)) = self.most_volume {
            self.most_volume = volume.map(|v| if v > best + 1e-9 * best.max(1.0) { (v, k) } else { (best, at) });
        }
    }
}

/// Contiguous runs of samples, as study step ranges.
fn ranges(steps: &[f64], samples: &[usize]) -> Vec<[f64; 2]> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &k in samples {
        match out.last_mut() {
            Some(run) if run.1 + 1 == k => run.1 = k,
            _ => out.push((k, k)),
        }
    }
    out.into_iter().map(|(a, b)| [steps.get(a).copied().unwrap_or(0.0), steps.get(b).copied().unwrap_or(0.0)]).collect()
}

/// The pairs of parts a check looks at, as `motion.interference` and `joint.sweep` take them:
/// `occurrences` against each other (or each only `against` others), the design's contact sets
/// with `contact_sets`, else every occurrence and any root bodies. Refused where too many of their
/// bodies are near each other as the check starts.
pub(super) fn checked_pairs(s: &Session, p: &Value, cmd: &str) -> Result<ContactGeometry> {
    let geometry = listed_pairs(s, p, cmd)?;
    // Counted once `against` and `exclude_pairs` have left out theirs.
    geometry.within_limit(s).map_err(|e| advised(p, cmd, e))?;
    Ok(geometry)
}

/// A refusal of the pairs `p` lists, with what to change in the call.
fn advised(p: &Value, cmd: &str, e: EngineError) -> EngineError {
    let advice = match (p.get("occurrences").is_some(), p.get("against").is_some_and(|v| !v.is_null())) {
        (false, _) => "check fewer parts: list the `occurrences`",
        (true, true) => "list fewer or smaller parts in `occurrences` or `against`",
        (true, false) => "list fewer or smaller parts in `occurrences`",
    };
    match e {
        // Already says what to change on the body it names.
        EngineError::BadParams { msg, .. } if msg.contains(TOO_FINELY_MESHED) => bad(cmd, msg),
        EngineError::BadParams { msg, .. } => bad(cmd, format!("{msg} ({advice})")),
        e => e,
    }
}

/// [`checked_pairs`] however many are near each other: a check under way, whose work limits hold
/// what comes near later, reads its pairs again with this.
fn listed_pairs(s: &Session, p: &Value, cmd: &str) -> Result<ContactGeometry> {
    let everything = || {
        let mut ids: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
        ids.push(0);
        vec![ids]
    };
    let against = p.get("against").filter(|v| !v.is_null());
    if against.is_some() && p.get("occurrences").is_none() {
        return Err(bad(cmd, "`against` checks the `occurrences` against other parts: list them too"));
    }
    let mut crossing = None;
    let sets: Vec<Vec<u64>> = match (p.get("occurrences"), bool_(p, "contact_sets").unwrap_or(false)) {
        (Some(_), true) => return Err(bad(cmd, "give `occurrences` or `contact_sets`, not both")),
        (Some(_), false) => {
            let list = occurrences_with_root(s, p, cmd)?;
            let root_bodies = s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == 0).count();
            let member_count = |ids: &[u64]| ids.iter().map(|&id| if id == 0 { root_bodies.max(1) } else { 1 }).sum::<usize>();
            let other = against.map(|v| against_parts(s, v, &list, cmd)).transpose()?;
            if member_count(&list) + other.as_deref().map_or(0, member_count) < 2 {
                return Err(bad(cmd, "list two or more occurrences to check against each other"));
            }
            if let Some(other) = other {
                let list: BTreeSet<_> = list.into_iter().collect();
                let other: BTreeSet<_> = other.into_iter().collect();
                let both = list.union(&other).copied().collect();
                crossing = Some((list, other));
                vec![both]
            } else {
                vec![list]
            }
        }
        (None, true) => {
            let a = &s.doc.assembly;
            let sets: Vec<Vec<u64>> =
                if a.contact_all { everything() } else { a.contact_sets.iter().filter(|c| !c.suppressed).map(|c| c.occurrences.clone()).collect() };
            if sets.is_empty() {
                return Err(bad(cmd, "the design has no contact sets"));
            }
            sets
        }
        (None, false) => everything(),
    };
    let mut geometry = ContactGeometry::of_sets(s, &sets).map_err(|e| advised(p, cmd, e))?;
    if let Some((a, b)) = &crossing {
        let in_set = |m: &MemberKey, set: &BTreeSet<u64>| match m {
            MemberKey::Occurrence(id) => set.contains(id),
            MemberKey::RootBody(_) => set.contains(&0),
        };
        geometry.keep_pairs(|x, y| (in_set(x, a) && in_set(y, b)) || (in_set(y, a) && in_set(x, b)));
    }
    geometry.exclude(&excluded_pairs(s, p, cmd, &geometry)?);
    Ok(geometry)
}

/// `"*"` checks the selection against the rest of the design. Keep a literal
/// occurrence named "*" addressable through the list form.
fn against_parts(s: &Session, v: &Value, selected: &[u64], cmd: &str) -> Result<Vec<u64>> {
    let star_list = matches!(v.as_array().map(Vec::as_slice), Some([name]) if name == "*" && occurrence_id(s, Some(name), cmd).is_err());
    if v != "*" && !star_list {
        return occurrences_with_root(s, &json!({"occurrences": v}), cmd);
    }
    if selected.is_empty() {
        return Err(bad(cmd, "list the occurrences to check against the rest of the design"));
    }
    // Include only top-level occurrences and the root. ContactGeometry tags each
    // body with its deepest listed ancestor. This keeps a selected assembly together
    // and lets a selected child check against the rest of its parent.
    let selected: BTreeSet<_> = selected.iter().copied().collect();
    Ok(s.doc.active_occurrences().filter(|o| o.parent == 0).map(|o| o.id).chain(std::iter::once(0)).filter(|id| !selected.contains(id)).collect())
}

/// `exclude_pairs`: `[[a, b]…]`, occurrences by id or name (0 or `"root"` for root bodies)
/// or individual bodies by their placed names. Existing occurrence names take precedence.
/// A body its feature failed to build here (a cable at a pose it cannot reach) is still a body
/// of the design: it has no pairs at this pose, so a pair that names it is skipped, not refused.
fn excluded_pairs(s: &Session, p: &Value, cmd: &str, geometry: &ContactGeometry) -> Result<Vec<(Exclude, Exclude)>> {
    let list = match p.get("exclude_pairs") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(bad(cmd, "`exclude_pairs` must list pairs: [[a, b]…]")),
    };
    if list.len() > MAX_EXCLUDED {
        return Err(bad(cmd, format!("`exclude_pairs` lists more than {MAX_EXCLUDED} pairs")));
    }
    let bodies = std::cell::OnceCell::new();
    let side = |v: &Value| match occurrence_id(s, Some(v), cmd) {
        Ok(id) => Ok(Some(Exclude::Occurrence(id))),
        Err(e) => {
            let Some(name) = v.as_str() else { return Err(e) };
            match bodies.get_or_init(|| geometry.body_indices(s)).get(name) {
                Some(index) => Ok(Some(Exclude::Body(*index))),
                None if crate::cmd::inspect::unbuilt_body(s, name).is_some() => Ok(None),
                None => Err(bad(cmd, format!("`exclude_pairs`: {v} names neither an occurrence nor a body in the check"))),
            }
        }
    };
    list.iter()
        .filter_map(|pair| match pair.as_array().map(Vec::as_slice) {
            Some([a, b]) => {
                let (x, y) = match (side(a), side(b)) {
                    (Err(e), _) | (_, Err(e)) => return Some(Err(e)),
                    (Ok(x), Ok(y)) => (x, y),
                };
                if x == y && (matches!(x, Some(Exclude::Body(_))) || (x.is_none() && a == b)) {
                    return Some(Err(bad(cmd, "each of `exclude_pairs` names two different bodies")));
                }
                if x == y && x.is_some_and(|x| x != Exclude::Occurrence(0)) {
                    return Some(Err(bad(cmd, "each of `exclude_pairs` names two different occurrences")));
                }
                // A side that is not built has no pairs at this pose.
                Some(Ok((x?, y?)))
            }
            _ => Some(Err(bad(cmd, "each of `exclude_pairs` is a pair: [a, b]"))),
        })
        .collect()
}

/// Where a body placed through `path` (occurrence ids, from the top) sits: its component and
/// the occurrences' names (#5963).
pub(crate) fn part_place(doc: &Document, path: &[u64]) -> PartPlace {
    let occurrence = |id: &u64| doc.occurrences.iter().find(|o| o.id == *id);
    let component = path.last().and_then(occurrence).map(|o| o.component).unwrap_or(0);
    PartPlace {
        component: doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default(),
        path: path.iter().map(|id| occurrence(id).map(|o| o.name.clone()).unwrap_or_default()).collect(),
        path_ids: path.to_vec(),
    }
}

pub(super) fn interference(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.interference";
    let seconds = match p.get("budget_s") {
        None | Some(Value::Null) => None,
        Some(_) => match num(p, "budget_s") {
            Some(v) if v > 0.0 && v <= MAX_BUDGET_S => Some(v),
            _ => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {MAX_BUDGET_S}"))),
        },
    };
    interference_within(s, p, MAX_WORK, seconds)
}

/// `motion.interference` with at most `budget` collision work (see `ContactGeometry::hits`), or,
/// given `seconds`, with that time instead: the work is then not counted against a budget, and
/// the time is looked at before each sample, so the last one may run past it (#7855).
/// Leaves out of `geometry` the pairs of bodies declared intended in `s` (for the session, or saved
/// in the design, #32248), and returns them as the reply lists them.
pub(super) fn set_aside_intended(s: &Session, geometry: &mut ContactGeometry) -> Vec<DeclaredPair> {
    let declared = crate::cmd::interference::Declared::new(s);
    let st = s.model.state();
    let world = |name: &str, path: &[u64]| {
        let component = path.last().and_then(|id| s.doc.occurrences.iter().find(|o| o.id == *id)).map_or(0, |o| o.component);
        s.doc.world_body_name(&st, name, component, path)
    };
    geometry
        .set_aside(|(an, ap), (bn, bp)| {
            let (a, b) = (world(an, ap), world(bn, bp));
            let reason = declared.reason(&a, &b)?.to_string();
            Some((a, b, reason))
        })
        .into_iter()
        .map(|(a, b, reason)| DeclaredPair { a, b, reason })
        .collect()
}

pub(super) fn interference_within(s: &mut Session, p: &Value, budget: usize, seconds: Option<f64>) -> Result<Value> {
    let cmd = "motion.interference";
    let deadline = seconds.and_then(|v| std::time::Duration::try_from_secs_f64(v).ok()).and_then(|d| web_time::Instant::now().checked_add(d));
    let budget = if deadline.is_some() { usize::MAX } else { budget };
    let m = s.doc.assembly.studies.get(study_index(s, p, cmd)?).cloned().ok_or_else(|| bad(cmd, "study"))?;
    let m = if m.has_model_keys() { m } else { super::resolve_study(s, &m, cmd)? };
    let sample_steps = interference_steps(p, &m, cmd)?;
    let n = sample_steps.len();
    let mut geometry = checked_pairs(s, p, cmd)?;
    // Pairs declared intended, for the session or saved in the design (#32248), are not checked:
    // listed apart, with why.
    let mut intended = set_aside_intended(s, &mut geometry);
    // Each pair listed, in either order, so one a rebuild sets aside again is listed once.
    let mut listed: std::collections::HashSet<(String, String)> =
        intended.iter().flat_map(|x| [(x.a.clone(), x.b.clone()), (x.b.clone(), x.a.clone())]).collect();
    let mut found: BTreeMap<(MemberKey, MemberKey), Collision> = BTreeMap::new();
    let (mut work, mut checked, mut truncated) = (0usize, 0usize, false);
    let mut last_checked = None;
    let mut booleans = MAX_BOOLEANS;
    // A design with a Cable feature, whose body follows the joints, is rebuilt and its geometry
    // read again at every pose (a body made from the cable's, or one a study's configuration
    // turns on, follows too); the others move as they are. Where a cable fails to build, the
    // sample is not clear.
    let follows = s.doc.features.iter().any(|f| matches!(f.kind, FeatureKind::CableBody { .. }));
    let mut unbuilt: BTreeMap<u64, (String, Vec<usize>, String)> = BTreeMap::new();
    // Samples with a failed cable build, or a pair whose exact intersection failed, are not checked.
    let mut unchecked = std::collections::BTreeSet::new();
    let stop = play_rebuilding_at(s, &m, &sample_steps, false, follows, cmd, |t, k, rebuilt| {
        if deadline.is_some_and(|d| web_time::Instant::now() >= d) {
            truncated = true;
            return Ok(false);
        }
        if rebuilt || (k == 0 && m.has_model_keys()) || follows {
            geometry = listed_pairs(t, p, cmd)?;
            // A pair a rebuild brings in (a body a study's configuration turns on) is listed
            // too, once.
            for pair in set_aside_intended(t, &mut geometry) {
                if listed.insert((pair.a.clone(), pair.b.clone())) {
                    listed.insert((pair.b.clone(), pair.a.clone()));
                    intended.push(pair);
                }
            }
        }
        if follows {
            for f in t.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::CableBody { .. }) && !f.suppressed) {
                if let Some(error) = t.model.result(f.id).and_then(|r| r.error.as_ref()) {
                    let entry = unbuilt.entry(f.id).or_insert_with(|| (f.name.clone(), Vec::new(), error.to_string()));
                    entry.1.push(k);
                    unchecked.insert(k);
                }
            }
        }
        // Charge for placing the bodies and checking their bounds even when they are apart.
        work = work.saturating_add(geometry.placement_work());
        if work > budget {
            truncated = true;
            return Ok(false);
        }
        let (hits, complete) = match geometry.hits(t, &mut work, budget, true) {
            Ok(h) => h,
            Err(_) if work > budget => {
                truncated = true;
                return Ok(false);
            }
            Err(e) => return Err(e),
        };
        checked = k + 1;
        if !complete {
            unchecked.insert(k);
        }
        if !unchecked.contains(&k) {
            last_checked = Some(k);
        }
        for ((a, an), (b, bn), depth) in hits {
            // Each pair once, ordered by member key.
            let ((a, an), (b, bn)) = if a <= b { ((a, an), (b, bn)) } else { ((b, bn), (a, an)) };
            // The first MAX_VOLUMES pairs found have their shared volume worked out.
            let slots = found.len() < MAX_VOLUMES;
            let key = (a.clone(), b.clone());
            let c = found.entry(key).or_insert_with(|| Collision {
                names: (an, bn),
                samples: Vec::new(),
                depth: 0.0,
                most_volume: if slots {
                    Ok((0.0, k))
                } else {
                    Err(format!("more than {MAX_VOLUMES} pairs collide: only the first {MAX_VOLUMES} found have their volumes worked out"))
                },
            });
            if c.samples.last() == Some(&k) {
                continue;
            }
            c.samples.push(k);
            c.depth = c.depth.max(depth);
            if c.most_volume.is_ok() {
                c.take_volume(k, geometry.shared_volume(&t.doc, &a, &b, &mut booleans, MAX_BOOLEANS));
            }
        }
        Ok(true)
    })?;
    // Nothing checked is not clear.
    if truncated && checked == 0 {
        return Err(bad(
            cmd,
            match seconds {
                Some(_) => "the check ran out of its budget_s before its first step: give it more time or check fewer parts (occurrences, against)",
                None => "the check ran out of its work budget before its first step: check fewer parts (occurrences, against) or give it a budget_s",
            },
        ));
    }
    let mut list: Vec<(&(MemberKey, MemberKey), &Collision)> = found.iter().collect();
    list.sort_by_key(|(_, c)| c.samples.first().copied().unwrap_or(usize::MAX));
    let collisions: Vec<CollidingPair> = list
        .iter()
        .map(|(_, c)| {
            let (volume, deepest, not_measured) = match &c.most_volume {
                Ok((v, at)) => (Some(*v), sample_steps.get(*at).copied(), None),
                Err(why) => (None, None, Some(why.clone())),
            };
            let first = c.samples.first().and_then(|k| sample_steps.get(*k).copied());
            let last = c.samples.last().and_then(|k| sample_steps.get(*k).copied());
            CollidingPair {
                a: c.names.0.clone(),
                b: c.names.1.clone(),
                first_step: first,
                last_step: last,
                steps: ranges(&sample_steps, &c.samples),
                depth_mm: c.depth,
                deepest_step: deepest,
                volume_mm3: volume,
                not_measured,
            }
        })
        .collect();
    // A check cut short says nothing about the steps it did not reach, so it is not clear (#7855).
    let clear = collisions.is_empty() && !truncated && unchecked.is_empty();
    let unbuilt: Vec<UnbuiltCable> = unbuilt
        .into_values()
        .map(|(cable, samples, reason)| UnbuiltCable {
            cable,
            first_step: samples.first().and_then(|k| sample_steps.get(*k).copied()).unwrap_or(0.0),
            steps: ranges(&sample_steps, &samples),
            reason,
        })
        .collect();
    // Fewer samples than steps (the limit, `samples`, `step_stride`, or `keyframes_only`) leaves steps between them unchecked.
    let note = (n <= m.steps as usize).then(|| {
        format!(
            "the study has {} steps and was to be checked at only {n} poses along it, not at every step: an overlap that begins and ends between two of them is missed",
            m.steps
        )
    });
    let reply = MotionInterference {
        study: m.name.clone(),
        steps: m.steps,
        clear,
        note,
        collisions,
        unbuilt,
        intended,
        pairs: geometry.pair_count(),
        // A sample the budget stopped at was recorded before it was checked: only those below
        // `checked` are taken off.
        samples: checked - unchecked.range(..checked).count(),
        truncated,
        checked_to: if truncated { last_checked.and_then(|k| sample_steps.get(k).copied()) } else { None },
        budget_s: seconds,
        stop: stop.stop,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    /// Cube B (x 20…30) slides from 10 mm away until it touches A (x 0…10) over the 15 steps of
    /// study "Push": nothing ever overlaps.
    fn touching() -> Session {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 20)] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        let a = s.doc.find_component("A").and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
        run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
        run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
        run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
        run(&mut s, "motion.study", json!({"name": "Push", "steps": 15, "keys": [{"joint": "Rail", "points": [[0, 10], [15, 0]]}]}));
        s
    }

    /// #7855: a check its work budget cuts short is not clear, though nothing collided in the
    /// steps it reached.
    #[test]
    fn a_check_cut_short_is_not_clear() {
        let mut s = touching();
        let p = json!({"study": "Push"});
        let full = run(&mut s, "motion.interference", p.clone());
        assert!(full["clear"] == true && full["truncated"] == false && full["samples"] == 16, "{full}");
        assert!(full.get("budget_s").is_none(), "{full}");
        // The least work that checks a first step stops long before the last.
        let cut = (0..31).find_map(|i| interference_within(&mut s, &p, 1usize << i, None).ok()).unwrap_or_default();
        assert!(cut["truncated"] == true && cut["samples"].as_u64().is_some_and(|n| (1..16).contains(&n)), "{cut}");
        assert!(cut["collisions"] == json!([]) && cut["clear"] == false, "{cut}");
    }

    #[test]
    fn a_disjoint_motion_sample_charges_two_placements_and_one_pair() {
        let mut s = touching();
        let p = json!({"study": "Push", "occurrences": ["A", "B"]});
        assert!(interference_within(&mut s, &p, 2, None).is_err());
        let r = interference_within(&mut s, &p, 3, None).unwrap();
        assert_eq!(r["samples"], 1, "{r}");
        assert_eq!(r["truncated"], true, "{r}");
        assert_eq!(r["collisions"], json!([]), "{r}");
    }

    /// #7855: given `budget_s`, the time is the budget, not the work: the smallest work budget,
    /// which stops a check before its first step, no longer stops it.
    #[test]
    fn a_time_budget_takes_the_place_of_the_work_budget() {
        let mut s = touching();
        let p = json!({"study": "Push"});
        assert!(interference_within(&mut s, &p, 1, None).is_err(), "one unit of work checks no step");
        let timed = interference_within(&mut s, &p, 1, Some(600.0)).unwrap_or_default();
        assert!(timed["clear"] == true && timed["truncated"] == false && timed["samples"] == 16, "{timed}");
        let r = run(&mut s, "motion.interference", json!({"study": "Push", "budget_s": 600}));
        assert!(r["clear"] == true && r["samples"] == 16 && r["budget_s"] == 600.0, "{r}");
    }

    /// The differences are exact for a quadratic: its velocity and acceleration everywhere,
    /// the ends too.
    #[test]
    fn finite_differences_follow_a_polynomial() {
        let h = 0.5;
        let f = |x: f64| 2.0 * x * x - 3.0 * x + 1.0;
        let v: Vec<f64> = (0..7).map(|k| f(k as f64 * h)).collect();
        let d = derivative(&v, h);
        let a = second_derivative(&v, h);
        for (k, (dk, ak)) in d.iter().zip(&a).enumerate() {
            let x = k as f64 * h;
            assert!((dk - (4.0 * x - 3.0)).abs() < 1e-9, "{k}: {dk}");
            assert!((ak - 4.0).abs() < 1e-9, "{k}: {ak}");
        }
        assert_eq!(derivative(&[1.0, 3.0], 2.0), vec![1.0, 1.0]);
        assert_eq!(second_derivative(&[1.0, 3.0], 2.0), vec![0.0, 0.0]);
        assert_eq!(derivative(&[5.0], 1.0), vec![0.0]);
        assert!(derivative(&[], 1.0).is_empty());
    }

    #[test]
    fn angles_unwrap_across_half_turns() {
        let mut v = vec![170.0, 179.0, -172.0, -160.0, 175.0];
        unwrap_degrees(&mut v);
        assert_eq!(v, vec![170.0, 179.0, 188.0, 200.0, 175.0]);
        // Half a turn a sample is a step, not a wrap.
        let mut v = vec![0.0, 180.0, 360.0];
        unwrap_degrees(&mut v);
        assert_eq!(v, vec![0.0, 180.0, 360.0]);
    }

    /// Root component bodies participate in `motion.interference` and `joint.sweep` by default and
    /// when the root is named (`0` or `"root"`) in `occurrences`, `against`, or `exclude_pairs`
    /// (#27443).
    #[test]
    fn root_bodies_are_checked_by_motion_interference_and_joint_sweep() {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"length": 60, "width": 20, "height": 10, "corner": [-30, -30, -40], "operation": "new", "body_name": "BaseBox"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -25, -5], "operation": "new", "body_name": "ArmBox"}),
        );
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true, "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["BaseBox"], "component": "Base"}));
        run(&mut s, "component.create", json!({"name": "Arm", "activate": false}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["ArmBox"], "component": "Arm"}));
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "revolute",
                "name": "Hinge",
                "flip": true,
                "limits": [[-10, 100]],
                "a": {"occurrence": "Base:1", "point": [0, 0, 0], "z": [0, 1, 0]},
                "b": {"occurrence": "Arm:1", "point": [0, 0, 0], "z": [0, 1, 0]}
            }),
        );
        run(&mut s, "motion.study", json!({"name": "Swing", "steps": 4, "keys": [{"joint": "Hinge", "points": [[0, 0], [4, 90]]}]}));
        // A 4 mm cube in the root component sitting completely inside ArmBox at every step (64 mm³).
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [-2, -22, -2], "operation": "new", "body_name": "RootBox"}));

        let assert_hits_root = |r: &Value, expected_pairs: u64| {
            assert_eq!(r["clear"], false, "{r}");
            assert_eq!(r["pairs"], expected_pairs, "{r}");
            let cols = r["collisions"].as_array().unwrap();
            assert_eq!(cols.len(), 1, "{r}");
            let pair = [cols[0]["a"].as_str().unwrap(), cols[0]["b"].as_str().unwrap()];
            assert!(pair.contains(&"Arm:1") && pair.contains(&"RootBox"), "{r}");
            let vol = cols[0]["volume_mm3"].as_f64().unwrap();
            assert!((vol - 64.0).abs() < 1e-3, "expected 64 mm³ overlap, got {vol}: {r}");
        };

        // Default checks Base:1, Arm:1, and RootBox (3 pairs).
        assert_hits_root(&run(&mut s, "motion.interference", json!({"study": "Swing"})), 3);

        // Naming the root as 0 or "root" against Base:1 and Arm:1 checks only the 2 root pairs.
        assert_hits_root(&run(&mut s, "motion.interference", json!({"study": "Swing", "occurrences": [0], "against": ["Base:1", "Arm:1"]})), 2);
        assert_hits_root(&run(&mut s, "motion.interference", json!({"study": "Swing", "occurrences": ["root"], "against": ["Base:1", "Arm:1"]})), 2);

        // `exclude_pairs` accepts 0 / "root" too.
        let excluded = run(&mut s, "motion.interference", json!({"study": "Swing", "exclude_pairs": [["root", "Arm:1"]]}));
        assert_eq!(excluded["clear"], true, "{excluded}");
        assert_eq!(excluded["pairs"], 2, "{excluded}");

        // A single root body alone is rejected as fewer than two members.
        let one_root = s.execute("motion.interference", &json!({"study": "Swing", "occurrences": [0]})).unwrap_err().to_string();
        assert!(one_root.contains("list two or more occurrences"), "{one_root}");

        // A second root body is its own member: `against` pairs each root body against Arm:1 only,
        // `occurrences: [0]` expands to the two root bodies, and `exclude_pairs: [["root", "root"]]`
        // excludes root-root pairs.
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 4, "corner": [-1, -22, -2], "operation": "new", "body_name": "RootOverlap"}),
        );
        let two_roots = run(&mut s, "motion.interference", json!({"study": "Swing", "occurrences": [0], "against": ["Arm:1"]}));
        assert_eq!(two_roots["pairs"], 2, "{two_roots}");
        let root_only = run(&mut s, "motion.interference", json!({"study": "Swing", "occurrences": ["root"]}));
        assert_eq!(root_only["clear"], false, "{root_only}");
        assert_eq!(root_only["pairs"], 1, "{root_only}");
        let root_pair = [root_only["collisions"][0]["a"].as_str().unwrap(), root_only["collisions"][0]["b"].as_str().unwrap()];
        assert!(root_pair.contains(&"RootBox") && root_pair.contains(&"RootOverlap"), "{root_only}");
        let root_excluded = run(&mut s, "motion.interference", json!({"study": "Swing", "occurrences": [0], "exclude_pairs": [["root", "root"]]}));
        assert_eq!(root_excluded["clear"], true, "{root_excluded}");
        assert_eq!(root_excluded["pairs"], 0, "{root_excluded}");

        // Nested child occurrence C under parent P is a separate member in default selection, so
        // P's collision volume against a root body counts only P's own body, not C's.
        let mut nested = Session::default();
        run(&mut nested, "component.create", json!({"name": "Parent", "grounded": true}));
        run(&mut nested, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [0, 0, 0], "body_name": "ParentCube"}));
        run(&mut nested, "component.create", json!({"name": "Child"}));
        run(&mut nested, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [10, 0, 0], "body_name": "ChildCube"}));
        run(&mut nested, "component.activate", json!({"component": "root"}));
        run(
            &mut nested,
            "solid.box",
            json!({"length": 20, "width": 10, "height": 10, "corner": [-2, -2, -2], "operation": "new", "body_name": "RootSlab"}),
        );
        run(&mut nested, "motion.study", json!({"name": "Still", "steps": 2, "keys": []}));
        let nested_res = run(&mut nested, "motion.interference", json!({"study": "Still"}));
        let cols = nested_res["collisions"].as_array().unwrap();
        assert_eq!(cols.len(), 2, "Parent:1 and Child:1 each collide separately with RootSlab: {nested_res}");
        for col in cols {
            let vol = col["volume_mm3"].as_f64().unwrap();
            assert!((vol - 8.0).abs() < 1e-3, "expected 8 mm³ per member, not combined 16 mm³: {nested_res}");
        }

        // A selected assembly brings its children. The parent stays checked when
        // only the child is selected, and the root can be on either side (#32653).
        for (selection, expected) in [(json!("Parent"), 1), (json!("Child"), 2), (json!(0), 1)] {
            let args = json!({"study": "Still", "occurrences": [selection], "against": "*"});
            let r = run(&mut nested, "motion.interference", args);
            assert_eq!(r["pairs"], expected, "{selection}: {r}");
        }
        let args = json!({"study": "Still", "occurrences": ["Parent"], "against": "*", "exclude_pairs": [["ChildCube", "RootSlab"]]});
        let r = run(&mut nested, "motion.interference", args);
        let volume = r["collisions"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - 8.0).abs() < 1e-3, "{r}");

        // Contact sets still refuse the root as an occurrence.
        let err = s.execute("contact.create", &json!({"occurrences": [0, "Arm:1"]})).unwrap_err().to_string();
        assert!(err.contains("the root is not an occurrence"), "{err}");

        // `joint.sweep` also checks root bodies when sliding toward a root obstacle.
        let mut sw = touching();
        // In `touching()`, B is at x 20..30 and slides toward A (x 0..10) as Rail goes 10 -> 0.
        // Place a root obstacle at x 14..16 so B hits it after moving 4 mm (at Rail = 6).
        run(&mut sw, "solid.box", json!({"length": 2, "width": 10, "height": 10, "corner": [14, 0, 0], "operation": "new", "body_name": "Stop"}));
        let sweep = run(&mut sw, "joint.sweep", json!({"joint": "Rail", "from": 10, "to": 0, "occurrences": ["B:1"], "against": ["root"]}));
        let stopped_at = sweep["stopped_at"].as_f64().unwrap();
        assert!((stopped_at - 6.0).abs() < 0.05, "expected stop near Rail = 6: {sweep}");
        let by = [sweep["stopped_by"]["a"].as_str().unwrap(), sweep["stopped_by"]["b"].as_str().unwrap()];
        assert!(by.contains(&"B:1") && by.contains(&"Stop"), "{sweep}");
    }

    #[test]
    fn interference_step_stride_and_keyframes_only_limit_checked_samples() {
        let mut s = touching();
        run(&mut s, "motion.study", json!({"name": "Slide", "steps": 20, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 5], [20, 0]]}]}));
        let strided = run(&mut s, "motion.interference", json!({"study": "Slide", "step_stride": 5}));
        assert_eq!(strided["samples"], 5, "steps 0, 5, 10, 15, 20: {strided}");
        let kf = run(&mut s, "motion.interference", json!({"study": "Slide", "keyframes_only": true}));
        assert_eq!(kf["samples"], 3, "keyframes 0, 10, 20: {kf}");
        assert!(s.execute("motion.interference", &json!({"study": "Slide", "step_stride": 5, "keyframes_only": true})).is_err());
        assert!(s.execute("motion.interference", &json!({"study": "Slide", "step_stride": 0})).is_err());
    }
}
