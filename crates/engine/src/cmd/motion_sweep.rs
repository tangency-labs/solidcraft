//! Sweeping a joint until something touches: `joint.sweep` drives one joint value from `from`
//! toward `to` on a copy of the design (closed loops following on their branch), measures the
//! gaps between parts at each sample and bisects the first contact down to `refine`, so a hinge,
//! door or linkage answers how far it opens, what stops it and how much room each part has.
//! `joint.find_limits` sweeps each value both ways from where it is, for the joint dialog's Find
//! Limits.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::Document;
use solidcraft_doc::joints::{Joint, JointKind, Solution};

use super::analysis::{MAX_BUDGET_S, checked_pairs, part_place, set_aside_intended};
use super::contact_sweep::{
    ContactGeometry, Gap, GapAccuracy, GapWork, GivenUp, MAX_INTERSECTIONS, MemberKey, SharedVolumeError, member_pair, out_of_intersections, ran_out,
};
use super::{cannot_move, drive_can_move_anything, drive_with_contact, joint_id, moved, positions, value};
use crate::cmd::joints::coupling_words;
use crate::params::{bad, bool_, num};
use crate::schema::joint_sweep::{NearestGap, SampleGap, SweepResult, SweepSample, UncheckedPair};
use crate::schema::motion::{FindLimitsResult, FoundLimits, Overlap, PartPlace, Stop, Why};
use crate::{EngineError, Result, Session};

pub const SWEEP_DOC: &str = "joint: id|name; from, to: its value the sweep runs between (degrees for angles, mm for distances, \
     or expressions); index? (which value, default 0); step? (between samples, in the joint's unit; default: fine enough that \
     no part passes through another between two); refine?: mm (the first contact is bisected until no part moves more than \
     this between the last clear value and the touching one; default 0.01); occurrences?: [ids or names] (checked against \
     each other; default every occurrence), with against?: [ids or names] (check only against these) or \"*\" (against the rest \
     of the design), or contact_sets?: true (the pairs of the design's contact sets); exclude_pairs?: [[a, b]] (skip pairs \
     by occurrence id or name, including descendants, or placed body name; occurrences take precedence); budget_s?: seconds (at most 86400; past them \
     the sweep stops with what it found; its work is then not capped. Without it the work caps, 4096 samples, 64 bisection \
     steps and 500 million geometry work checks, stop it the same way); report_gaps?: bool (the nearest gap at \
     every sample, default false); apply?: bool (leave the design where the sweep stopped; default false: the design is not \
     changed) → stopped_at (the last value clear of contact, or where a loop or limit stopped it; null: it reached `to`), \
     stopped_by: {a, b, at: [x,y,z] (where they touch, world), a_part, b_part: {component, path: [occurrence names], path_ids} \
     (where each touching body sits)} | \"loop\" | \"limit\" | \"budget\" (stopped_at: the last value checked clear) | null, \
     samples: [{value, min_gap_mm?, pair?, parts?}], min_gap? (report_gaps: {part: {mm, at_value, to}}, the nearest each part came to another), unit, gap_method \
     (\"brep\": measured on the solids), gap_tolerance_mm (largest gap error allowance), \
     pairs (checked), touching_at_start: [[a, b]] (pairs already touching at `from`, such as parts joined face to face or a door \
     on its frame: these stop it only once they pass into each other deeper than they start), touching_parts (where their \
     bodies sit), turning_in_place: [[a, b]] (pairs of touching_at_start with bodies that only turned about their own axis of \
     revolution, such as a shaft in its bearing, or a ball about its centre: those bodies were not measured, as such a turn cannot take them further into \
     each other), intended?: [{a, b, reason}] (pairs of bodies declared intended, for the session with inspect.interference's \
     exclude_pairs [a, b, reason] or saved in the design with assembly.intended_contact.add: not checked, so they never stop it), \
     budget_s, budget_exceeded, budget_ran_out: \"time\" | \"samples\" | \"bisections\" (a contact reported \
     less refined than `refine`) | \"intersections\" | \"work\" | null (with any stop, time, samples, intersections or work can also \
     mean a pair touching at the start was not checked exactly and may go in before it), unchecked_pairs? (pairs touching at `from` \
     left unchecked by the exact check: [{a, b, bodies: [a_body, b_body], why}], why \"cap\" or the kernel error), applied. The parts are tested at the samples and through the bisection; the motion is on a copy (closed loops \
     follow, contact sets do not stop it)";

pub const FIND_LIMITS_DOC: &str = "joint: id|name; index? (one value; default every value); refine?, step?, occurrences?, \
     against?, contact_sets?, exclude_pairs? (as joint.sweep) → values: [{index, dof, unit, value (now), min, max, min_by, max_by, range}], \
     each value swept both ways from where it is (a value a motion link sets is left out, and refused when it is the only one asked for), its own limits ignored, closed loops following; each side stops at the \
     first contact (bisected to `refine`), where a loop cannot close, or at another limit (another value's, or another joint's through a motion link): min_by/max_by {a, b, at} | \
     \"loop\" | \"limit\" | \"budget\" (its work ran out: the last value checked clear) | \"turn\" (an angle with no contact within a turn: a turn from the other side, or ±180° from \
     now when nothing is met at all) | \"range\" (a distance with no contact within the parts' reach: min/max null); \
     touching_at_start, overlapping_at_start: [{a, b, depth_mm}] (already passing into each other: they stop it only going \
     deeper; depth_mm is the certified lower bound, 0 for a part with no depth bound, such as an offset face, that is not stopped \
     by sharing more volume), intended?: [{a, b, reason}] (pairs declared intended, as joint.sweep: not checked), refine_mm, gap_method, gap_tolerance_mm, pairs (0: no two parts to check, so nothing is swept). The design is \
     not changed";

/// Most samples a sweep takes before its bisection: each is a solve.
const MAX_SAMPLES: usize = 4096;
/// Most bisection steps: each halves the bracket around the first contact.
const MAX_BISECTIONS: usize = 64;
/// What a sweep names as run out when these left the bracket wider than `refine`.
const OUT_OF_BISECTIONS: &str = "bisections";
/// Most clear samples a sweep keeps to find where a pair touching at its start begins to pass
/// into the other, with their exact shared volume: the earliest half (with the start) and the
/// latest half.
const KEPT_STEPS: usize = 64;
/// Most exact intersections that search makes in a sweep: a few to find the step among the
/// samples kept, the rest to halve it down to `refine`.
const MAX_EXACT_BOOLEANS: usize = 48;

/// Where a pair touching at a sweep's start was found to begin passing into the other (`run`):
/// the placement and value, the budget that left it short of `refine` if one did, and the
/// unchecked pair detail when an exact intersection failed during halving.
type Onset = (Arc<Document>, f64, Option<&'static str>, Option<UncheckedPair>);
/// Most gap work over a whole sweep (see `ContactGeometry::gaps`).
const MAX_WORK: usize = 500_000_000;
/// Most gap work each side of a limit search takes. A 32-bit build, the web, takes half
/// what its `usize` holds, so the work it adds up can still pass it.
const FIND_WORK: usize = {
    let most = MAX_WORK.saturating_mul(40);
    if most > usize::MAX / 2 { usize::MAX / 2 } else { most }
};

/// The nearest a part came to another along the sweep.
struct Nearest {
    mm: f64,
    at: f64,
    to: String,
}

/// One sweep of a joint value.
#[derive(Clone, Copy)]
struct Sweep {
    id: u64,
    index: usize,
    from: f64,
    to: f64,
    step: Option<f64>,
    refine: f64,
    report_gaps: bool,
    /// The gap work it may take.
    budget: usize,
    /// Cap on fallback exact intersections when no `deadline` is set.
    fallback_cap: usize,
    /// When it stops, done or not (`budget_s`).
    deadline: Option<web_time::Instant>,
    /// The value's own limit left out (the copy only).
    free: bool,
}

/// What a sweep found.
struct Swept {
    /// The last value clear of contact (or where a loop or limit stopped it), and what stopped
    /// it; `None`: it reached `to`.
    stop: Option<(f64, Stop)>,
    last_checked: f64,
    samples: Vec<SweepSample>,
    nearest: BTreeMap<String, Nearest>,
    touching: Vec<[String; 2]>,
    touching_parts: Vec<[PartPlace; 2]>,
    /// Pairs of `touching` with bodies left unmeasured at every sample, as one only turned about
    /// its own axis of revolution.
    turning: Vec<[String; 2]>,
    /// The budget that ran out (`time`, `samples`, `bisections`, `intersections`, `work`).
    ran_out: Option<&'static str>,
    /// Pairs touching at the start whose exact intersection check was left undone.
    unchecked_pairs: Vec<UncheckedPair>,
    /// Pairs of parts passing into each other at the start deeper than a touch: (a, b, mm).
    overlapping: Vec<(String, String, f64)>,
    pairs: usize,
    gap_accuracy: GapAccuracy,
    /// The pairs of bodies left to their triangles, as the solid search ran out of work on them.
    given_up: GivenUp,
    /// The design where it stopped.
    doc: Arc<Document>,
}

impl Swept {
    fn limit_stop(&self) -> Option<(f64, Stop)> {
        // A contact can be known farther along the sweep even when refinement ran out of work:
        // its last clear value is not a limit. Out of `bisections` it is one: the contact was
        // halved in on for as many steps as a value has digits, and only the drive's placement
        // noise is wider than `refine`.
        if self.ran_out.is_some_and(|why| why != OUT_OF_BISECTIONS) {
            let clear = self.stop.as_ref().map_or(self.last_checked, |(value, _)| *value);
            return Some((clear, Stop::Other(Why::Budget)));
        }
        self.stop.clone()
    }
}

/// The joint a command sweeps: its id, name and kind (a rigid joint is refused).
fn swept_joint(s: &Session, p: &Value, cmd: &str) -> Result<(u64, String, JointKind)> {
    let id = joint_id(s, p.get("joint"), cmd)?;
    let joint = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    if joint.kind.dofs().is_empty() {
        return Err(bad(cmd, "a rigid joint does not move"));
    }
    // A suppressed joint places nothing and keeps its value, so there is nothing to sweep.
    if super::keeps_value(&s.doc, id) {
        return Err(bad(cmd, format!("{} is suppressed: it moves nothing (joint.edit with suppressed: false turns it back on)", joint.name)));
    }
    Ok((id, joint.name.clone(), joint.kind))
}

/// Why value `index` of joint `id` has nothing to sweep: a motion link sets it, so driving it
/// moves nothing, which a sweep would report as clear all the way.
fn followed(s: &Session, id: u64, index: usize) -> Option<String> {
    let active = s.doc.active_assembly();
    let asm = &active.assembly;
    let link = asm.links.iter().find(|l| l.b == id && l.ib == index)?;
    if super::keeps_value(&s.doc, link.a) {
        return None;
    }
    let joint = |id: u64| asm.joints.iter().find(|j| j.id == id);
    let (follower, driver) = (joint(id)?, joint(link.a)?);
    let dof = |j: &Joint, i: usize| j.kind.dofs().get(i).copied().unwrap_or("value");
    let from = if link.a == id { "its".to_string() } else { format!("{}'s", driver.name) };
    Some(format!(
        "{}'s {} follows {from} {} through a motion link{}: sweep that value instead",
        follower.name,
        dof(follower, index),
        dof(driver, link.ia),
        coupling_words(link)
    ))
}

/// `index`, below `dofs` (`None`: not given).
fn value_index(p: &Value, dofs: usize, cmd: &str) -> Result<Option<usize>> {
    match p.get("index") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < dofs)
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("`index` must be below {dofs}, the joint's value count"))),
    }
}

/// A number above 0, at most `max` (`None`: not given).
fn positive(p: &Value, key: &str, max: f64, cmd: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x > 0.0 && *x <= max)
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a number above 0, at most {max}"))),
    }
}

/// The parts the command checks, refused when there are no two to check against each other.
fn pairs_to_check(s: &Session, p: &Value, cmd: &str) -> Result<ContactGeometry> {
    let geometry = checked_pairs(s, p, cmd)?;
    if !geometry.has_pairs() {
        return Err(bad(cmd, "no pairs of parts to check: list two or more `occurrences` with bodies, or give `against`"));
    }
    Ok(geometry)
}

pub(super) fn sweep(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.sweep";
    let (id, name, kind) = swept_joint(s, p, cmd)?;
    let index = value_index(p, kind.dofs().len(), cmd)?.unwrap_or(0);
    if let Some(why) = followed(s, id, index) {
        return Err(bad(cmd, why));
    }
    let angle = kind.is_angle(index);
    // Shown in degrees for angles, mm for distances.
    let shown = |v: f64| if angle { v.to_degrees() } else { v };
    let end = |key: &str| match p.get(key) {
        Some(v) => value(s, v, angle, cmd),
        None => Err(bad(cmd, format!("give `from` and `to`: the joint's values the sweep runs between (no `{key}`)"))),
    };
    let (from, to) = (end("from")?, end("to")?);
    let refine = positive(p, "refine", 1e3, cmd)?.unwrap_or(0.01);
    let step = positive(p, "step", 1e9, cmd)?.map(|x| if angle { x.to_radians() } else { x });
    let report_gaps = bool_(p, "report_gaps").unwrap_or(false);
    let apply = bool_(p, "apply").unwrap_or(false);
    let budget_s = match p.get("budget_s") {
        None | Some(Value::Null) => None,
        Some(_) => match num(p, "budget_s") {
            Some(v) if v > 0.0 && v <= MAX_BUDGET_S => Some(v),
            _ => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {MAX_BUDGET_S}"))),
        },
    };
    // Given a time, the work is not capped: the time is looked at before each sample and each
    // bisection step, as `motion.interference` does (#7855).
    let deadline = budget_s.and_then(|v| std::time::Duration::try_from_secs_f64(v).ok()).and_then(|d| web_time::Instant::now().checked_add(d));
    let budget = if deadline.is_some() { usize::MAX } else { MAX_WORK };
    let mut geometry = pairs_to_check(s, p, cmd)?;
    // Pairs declared intended, for the session or saved in the design (#32248), never stop it:
    // listed apart, with why.
    let intended = set_aside_intended(s, &mut geometry);
    let sweep = Sweep { id, index, from, to, step, refine, report_gaps, budget, fallback_cap: MAX_INTERSECTIONS, deadline, free: false };
    let r = run(s, geometry, sweep, GivenUp::new(), cmd)?;

    let applied = apply && !Arc::ptr_eq(&r.doc, &s.doc);
    if applied {
        let before_vals: Vec<(u64, Vec<f64>, Vec<Option<String>>)> = s
            .doc
            .assembly
            .joints
            .iter()
            .filter(|j| j.kind != JointKind::Rigid && (j.captured.is_none() || j.base_values.is_none()))
            .map(|j| (j.id, j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, j.kind.dofs().len())))
            .collect();
        let mut doc = (*r.doc).clone();
        doc.assembly.contact_enabled = s.doc.assembly.contact_enabled;
        if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id) {
            j.exprs.set_value(index, None);
        }
        let mut moved = BTreeSet::new();
        for (n, o) in doc.occurrences.iter().zip(&s.doc.occurrences) {
            if (n.id == o.id && n.transform != o.transform) || n.id != o.id {
                moved.insert(n.id);
            }
        }
        *s.doc_mut() = doc;
        let exploded = &s.exploded;
        s.pending_moves.retain(|occ_id, m| !moved.contains(occ_id) || exploded.get(occ_id) == Some(m));
        s.pending_move_records.retain(|rec| !moved.contains(&rec.occurrence));
        let mut pending = std::mem::take(&mut s.pending_joint_bases);
        for (jid, old_vals, old_exprs) in before_vals {
            if let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == jid) {
                let dofs = j.kind.dofs().len();
                let cur_exprs = crate::normalize_joint_exprs(&j.exprs.values, dofs);
                if j.values != old_vals || cur_exprs != old_exprs {
                    pending.entry(jid).or_insert((old_vals, old_exprs));
                }
            }
        }
        s.pending_joint_bases = pending;
    }
    let (stopped_at, stopped_by) = r.stop.map(|(v, stop)| (shown(v), stop)).unzip();
    let min_gap = report_gaps.then(|| r.nearest.into_iter().map(|(part, g)| (part, NearestGap { mm: g.mm, at_value: g.at, to: g.to })).collect());
    let reply = SweepResult {
        joint: id,
        name,
        index,
        unit: if angle { "deg" } else { "mm" },
        from: shown(from),
        to: shown(to),
        stopped_at,
        stopped_by,
        samples: r.samples,
        refine_mm: refine,
        gap_method: "brep",
        gap_tolerance_mm: r.gap_accuracy.error,
        pairs: r.pairs,
        touching_at_start: r.touching,
        touching_parts: r.touching_parts,
        turning_in_place: r.turning,
        intended,
        budget_s,
        budget_exceeded: r.ran_out.is_some(),
        budget_ran_out: r.ran_out,
        unchecked_pairs: r.unchecked_pairs,
        applied,
        min_gap,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

pub(super) fn find_limits(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.find_limits";
    // Every search is on a copy: the design is only read.
    let s: &Session = s;
    let (id, name, kind) = swept_joint(s, p, cmd)?;
    // Every value asked for, but those a motion link sets (the one named is refused).
    let asked: Vec<usize> = match value_index(p, kind.dofs().len(), cmd)? {
        Some(i) => vec![i],
        None => (0..kind.dofs().len()).collect(),
    };
    let indices: Vec<usize> = asked.iter().copied().filter(|i| followed(s, id, *i).is_none()).collect();
    if indices.is_empty()
        && let Some(why) = asked.iter().find_map(|i| followed(s, id, *i))
    {
        return Err(bad(cmd, why));
    }
    let refine = positive(p, "refine", 1e3, cmd)?.unwrap_or(0.01);
    let step = positive(p, "step", 1e9, cmd)?;
    // No two parts to check (the joint turns the only part with bodies): nothing can be met, but
    // a closed loop or a limit can still stop an angle, swept a degree at a time; a distance has
    // nothing to search over. Parts the call names that make no pair are refused, as
    // `joint.sweep` refuses them.
    let named = p.get("occurrences").is_some_and(|v| !v.is_null()) || bool_(p, "contact_sets").unwrap_or(false);
    let mut geometry = if named { pairs_to_check(s, p, cmd)? } else { checked_pairs(s, p, cmd)? };
    // Whether there are parts to search over is decided before pairs declared intended are set
    // aside: with only those, a distance is still searched over the parts' reach, so a loop or
    // limit can stop it.
    let paired = geometry.has_pairs();
    // Pairs declared intended, for the session or saved in the design (#32248), never stop it.
    let intended = set_aside_intended(s, &mut geometry);
    let now = s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.values.clone()).unwrap_or_default();
    // A distance is searched as far as the parts reach: past it, a straight move meets nothing new.
    let reach = if paired { geometry.reach(s)? } else { 0.0 };
    if paired && (!reach.is_finite() || reach <= 0.0) {
        return Err(bad(cmd, "the parts have no size to search over"));
    }
    let turn = std::f64::consts::TAU;
    let mut values = Vec::with_capacity(indices.len());
    let mut first: Option<Swept> = None;
    let mut accuracy = GapAccuracy::default();
    // A pair the solid search ran out of work on is not searched again by the sweeps after it.
    let mut given_up = GivenUp::new();
    for index in indices {
        let angle = kind.is_angle(index);
        let shown = |v: f64| if angle { v.to_degrees() } else { v };
        let c = now.get(index).copied().unwrap_or(0.0);
        if !c.is_finite() {
            return Err(bad(cmd, "the joint's value is not a number"));
        }
        let range = if angle { turn } else { reach };
        let step = match step {
            Some(x) => Some(if angle { x.to_radians() } else { x }),
            None if !paired => Some(1f64.to_radians()),
            None => None,
        };
        let mut side = |to: f64| {
            if !angle && !paired {
                return Ok(None);
            }
            let sweep = Sweep {
                id,
                index,
                from: c,
                to,
                step,
                refine,
                report_gaps: false,
                budget: FIND_WORK,
                fallback_cap: MAX_INTERSECTIONS,
                deadline: None,
                free: true,
            };
            let mut swept = run(s, geometry.clone(), sweep, std::mem::take(&mut given_up), cmd)?;
            given_up = std::mem::take(&mut swept.given_up);
            Ok::<_, EngineError>(Some(swept))
        };
        // (value, what stopped it) for each side; `None` value: no limit that side. An angle is
        // searched a turn up, then down to a turn below where that stopped: a span of at most a
        // turn, each side checked (a motion link can make the way down differ from the way up).
        let up = side(c + range)?;
        let up_stop = up.as_ref().and_then(Swept::limit_stop);
        let upper_limit = up_stop.as_ref().filter(|(_, by)| *by != Stop::Other(Why::Budget)).map_or(c, |(u, _)| *u);
        let down = side(if angle { upper_limit - turn } else { c - range })?;
        for sweep in up.iter().chain(&down) {
            accuracy.include(sweep.gap_accuracy);
        }
        let down = down.as_ref().and_then(Swept::limit_stop);
        let turned = |v: f64| (Some(v), Stop::Other(Why::Turn));
        let (min, max) = match (angle, up_stop, down) {
            (true, None, None) => (turned(c - turn / 2.0), turned(c + turn / 2.0)),
            (true, None, Some((d, by))) => {
                let upper = if by == Stop::Other(Why::Budget) { c + turn } else { d + turn };
                ((Some(d), by), turned(upper))
            }
            (true, Some((u, by)), None) => {
                let lower = if by == Stop::Other(Why::Budget) { c - turn } else { u - turn };
                (turned(lower), (Some(u), by))
            }
            (_, up, down) => {
                let found = |stop: Option<(f64, Stop)>| stop.map_or((None, Stop::Other(Why::Range)), |(v, by)| (Some(v), by));
                (found(down), found(up))
            }
        };
        values.push(FoundLimits {
            index,
            dof: kind.dofs().get(index).copied().unwrap_or("value").to_string(),
            unit: if angle { "deg" } else { "mm" }.to_string(),
            value: shown(c),
            min: min.0.map(shown),
            max: max.0.map(shown),
            min_by: min.1,
            max_by: max.1,
            range: shown(range),
        });
        if first.is_none() {
            first = up;
        }
    }
    let reply = FindLimitsResult {
        joint: id,
        name,
        values,
        refine_mm: refine,
        gap_method: "brep".into(),
        gap_tolerance_mm: accuracy.error,
        pairs: first.as_ref().map_or(0, |f| f.pairs),
        touching_at_start: first.as_ref().map(|f| f.touching.clone()).unwrap_or_default(),
        overlapping_at_start: first
            .map(|f| f.overlapping)
            .unwrap_or_default()
            .into_iter()
            .map(|(a, b, depth_mm)| Overlap { a, b, depth_mm })
            .collect(),
        intended,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Drive the value `sw` names from `sw.from` toward `sw.to` on a copy of `s`, checking the pairs
/// of `geometry` at each sample, and bisect the first contact. The pairs in `given_up` are measured
/// to their wider tolerance from the start.
fn run(s: &Session, mut geometry: ContactGeometry, sw: Sweep, given_up: GivenUp, cmd: &str) -> Result<Swept> {
    let Sweep { id, index, from, to, step, refine, report_gaps, budget, fallback_cap, deadline, free } = sw;
    let (dofs, angle) =
        s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| (j.kind.dofs().len(), j.kind.is_angle(index))).ok_or_else(|| bad(cmd, "joint"))?;
    let shown = |v: f64| if angle { v.to_degrees() } else { v };
    // On a copy, played from where the parts are placed; contact sets do not stop it.
    let mut t = s.scratch();
    t.clear_pending_moves();
    t.doc_mut().assembly.contact_enabled = false;
    if free && let Some(limit) = t.doc_mut().assembly.joints.iter_mut().find(|j| j.id == id).and_then(|j| j.limits.get_mut(index)) {
        *limit = None;
    }
    let given = BTreeSet::from([(id, index)]);
    let drive_to = |t: &mut Session, v: f64| -> Result<(Value, Solution)> {
        let mut q = t.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.values.clone()).unwrap_or_default();
        q.resize(q.len().max(dofs), 0.0);
        if let Some(x) = q.get_mut(index) {
            *x = v;
        }
        drive_with_contact(t, &[(id, q)], &given)
    };
    let reached = |t: &Session| t.doc.assembly.joints.iter().find(|j| j.id == id).and_then(|j| j.values.get(index).copied()).unwrap_or(0.0);

    let before_from = positions(&t);
    let (r, sol) = drive_to(&mut t, from)?;
    // A joint that can move nothing (its chain joined to nothing grounded, say, or a motion link
    // between ungrounded chains) leaves the parts where they are at every sample, which would read
    // as clear all the way.
    if let Some((why, _)) = cannot_move(&t, &sol, id) {
        return Err(bad(cmd, why));
    }
    let after_from = positions(&t);
    if moved(&before_from, &after_from).next().is_none() && !drive_can_move_anything(&t, id, index, from, step.unwrap_or(0.0), free) {
        return Err(bad(cmd, "driving this joint moves nothing"));
    }
    if r["stopped_by_loop"].is_object() {
        return Err(bad(cmd, "the joint cannot reach `from`: a closed loop it is in does not close there"));
    }
    if (reached(&t) - from).abs() > 1e-9 {
        return Err(bad(cmd, "`from` is outside the joint's limits"));
    }
    let scale = geometry.scale();
    // Nearer than this is touching (well below any `refine`).
    let touch = 1e-6 * scale;
    let mut work = GapWork::after(given_up, budget);
    // Pairs touching where the sweep starts (parts joined face to face, a door on its frame)
    // stop it only when their penetration grows beyond the margin for the pair:
    // a door resting on its frame cannot sweep through it. Each pair of their
    // bodies is held to its own depth: pins already in each other don't hide arms of the same
    // parts meeting later, and plates that only come flush (parts end to end) never stop it.
    // A work cap stops the sweep with what it found (#5963): `ran` names the one that ran out.
    let mut ran: Option<&'static str> = None;
    let place = |g: &ContactGeometry, i: usize| part_place(&s.doc, g.body_path(i));
    let Some(start) = within(geometry.gaps_within(&t, touch, &mut work), &mut ran)? else {
        return Ok(unchecked(from, ran, &geometry, work, t.doc.clone()));
    };
    let touching: BTreeSet<(MemberKey, MemberKey)> = start.iter().map(|g| member_pair(&g.a.0, &g.b.0)).collect();
    let touching_names: Vec<[String; 2]> = start.iter().map(|g| [g.a.1.clone(), g.b.1.clone()]).collect();
    let touching_parts: Vec<[PartPlace; 2]> = start.iter().map(|g| [place(&geometry, g.bodies.0), place(&geometry, g.bodies.1)]).collect();
    let resting = geometry.take_pairs(|x, y| touching.contains(&member_pair(x, y)));
    let rest_depth = if resting.has_pairs() {
        match within(resting.depths(&t, &mut work.spent, budget, Some(touch)), &mut ran)? {
            Some(d) => d,
            None => return Ok(unchecked(from, ran, &geometry, work, t.doc.clone())),
        }
    } else {
        Vec::new()
    };
    // A pair of bodies' own margin: flat faces against flat faces are exact.
    let margin = |i: usize| touch.max(2.0 * resting.pair_chord(i));
    // A pair of bodies one of which only turns about its own axis of revolution (a shaft in its
    // bearing) stands as it started, so it is not measured: measuring two round parts sliding on
    // each other at every sample used up the work cap within a few degrees. For each such pair,
    // whether it was left out at every sample so far.
    let start_doc = t.doc.clone();
    let start_frames = resting.frames_in(&start_doc)?;
    let left_out: std::cell::RefCell<Vec<Option<bool>>> = std::cell::RefCell::new(vec![None; resting.pair_count()]);
    let unchanged = |i: usize, frames: &[solidcraft_doc::Mat]| {
        let turned = resting.turned_in_frames(i, &start_frames, frames, touch);
        if let Some(every) = left_out.borrow_mut().get_mut(i) {
            *every = Some(every.unwrap_or(true) && turned);
        }
        turned
    };
    // A pair touching at the start whose depth bracket does not decide (a face without a depth
    // enclosure, or a depth within the bracket's width of the margin) is decided by the exact shared
    // volume of its bodies, the intersection `overlaps` and `exact_onset` use, at most
    // `fallback_cap` (`MAX_INTERSECTIONS`) of them in a sweep without `budget_s` (with `budget_s`,
    // as many as the time allows: the deadline is looked at before each sample). Its volume at the
    // start, worked out once (NaN: the intersection failed); a pair with no depth bound at all is
    // worked out here, so that one already inside the other is known before the first sample.
    let fallback_booleans = std::cell::Cell::new(if deadline.is_some() { usize::MAX } else { fallback_cap });
    let start_volume: std::cell::RefCell<BTreeMap<usize, f64>> = std::cell::RefCell::default();
    let volume_at = |i: usize, doc: &Document| -> f64 {
        let mut booleans = fallback_booleans.get();
        let volume = resting.pair_volume(i, doc, &mut booleans).ok().filter(|v| v.is_finite()).unwrap_or(f64::NAN);
        fallback_booleans.set(booleans);
        volume
    };
    let at_start = |i: usize| -> f64 {
        let known = start_volume.borrow().get(&i).copied();
        known.unwrap_or_else(|| {
            let v = volume_at(i, &start_doc);
            start_volume.borrow_mut().insert(i, v);
            v
        })
    };
    // Inside the other at the start with no depth bound: its depth cannot be compared with the
    // start's, and a shared volume that grows as it slides is no deeper contact, so the volume
    // does not stop it (nor does `exact_onset` at the sweep's end).
    let unbounded_inside = |i: usize| rest_depth.get(i).is_some_and(|d| d.upper.is_infinite()) && at_start(i) > 0.0;
    // Parts already passing into each other, deeper than a touch: the deepest of their bodies (the
    // certified lower bound, 0 for a pair with no depth bound that shares volume).
    let mut overlapping: BTreeMap<(MemberKey, MemberKey), (String, String, f64)> = BTreeMap::new();
    for (i, depth) in rest_depth.iter().enumerate() {
        if (depth.lower > margin(i) || unbounded_inside(i))
            && let Some((a, b)) = resting.members(i)
        {
            let entry = overlapping.entry(member_pair(&a.0, &b.0)).or_insert((a.1, b.1, 0.0));
            entry.2 = entry.2.max(depth.lower);
        }
    }

    // The samples run to where the joint gets: a limit or a loop can stop it short of `to`, and
    // the default count is for the motion up to there. One more drive toward `to` then finds
    // what stops it.
    // Past the sample cap (or, without a `step`, the transform budget) the sweep stops at the
    // last sample it took (#5963).
    let (n, sample_to, cap, cut_by) = match step {
        Some(h) => {
            let n = ((to - from).abs() / h).ceil();
            if !n.is_finite() {
                return Err(bad(cmd, format!("`step` makes more than {MAX_SAMPLES} samples: take a larger step")));
            }
            (n.min(usize::MAX as f64) as usize, to, MAX_SAMPLES, "samples")
        }
        None => {
            let mut end = t.scratch();
            drive_to(&mut end, to)?;
            let (n, allowed) = geometry.samples_within(&t, &end.doc).map_err(|e| match e {
                EngineError::BadParams { msg, .. } => bad(cmd, format!("{msg} (or give a `step`)")),
                e => e,
            })?;
            let got = reached(&end);
            (n, if (got - to).abs() > 1e-9 && got.is_finite() { got } else { to }, allowed, if n > MAX_SAMPLES { "samples" } else { "work" })
        }
    };
    let n = n.max(1);
    let cut = n > cap;
    let targets: Vec<f64> = (1..=n.min(cap))
        .map(|k| from + (sample_to - from) * k as f64 / n as f64)
        .chain((!cut && (sample_to - to).abs() > 1e-9).then_some(to))
        .collect();

    let mut samples: Vec<SweepSample> = Vec::new();
    let mut nearest: BTreeMap<String, Nearest> = BTreeMap::new();
    let mut record = |t: &Session, v: f64, work: &mut GapWork, geometry: &ContactGeometry| -> Result<()> {
        if !report_gaps {
            samples.push(SweepSample { value: shown(v), gap: None });
            return Ok(());
        }
        let gaps = geometry.reported_gaps(t, work)?;
        let gap = match gaps.first() {
            Some(g) => SampleGap {
                min_gap_mm: Some(g.mm),
                pair: Some([g.a.1.clone(), g.b.1.clone()]),
                parts: Some([place(geometry, g.bodies.0), place(geometry, g.bodies.1)]),
            },
            None => SampleGap { min_gap_mm: None, pair: None, parts: None },
        };
        samples.push(SweepSample { value: shown(v), gap: Some(gap) });
        for g in &gaps {
            for (me, other) in [(&g.a.1, &g.b.1), (&g.b.1, &g.a.1)] {
                if nearest.get(me).is_none_or(|x| g.mm < x.mm) {
                    nearest.insert(me.clone(), Nearest { mm: g.mm, at: shown(v), to: other.clone() });
                }
            }
        }
        Ok(())
    };
    // Whether a pair whose bracket does not decide has passed into the other in `doc`: one that
    // shared no volume at the start once it shares any (as `overlaps`), one that shared some once it
    // shares a layer a touch deep across its size more (as `exact_onset`). A pair standing as it
    // started relative to the other has not; `None`: an intersection failed or the cap ran out.
    let passed_in = |i: usize, doc: &Document| -> Option<bool> {
        if !resting.pair_moved(i, &start_doc, doc) || unbounded_inside(i) {
            return Some(false);
        }
        let (start, now) = (at_start(i), volume_at(i, doc));
        if start.is_nan() || now.is_nan() {
            return None;
        }
        let size = resting.pair_size(i);
        let layer = if start > 0.0 { 1e-6 * size * size * size } else { 0.0 };
        Some(now > start + layer)
    };
    // The contact met, and for a pair touching where the sweep starts, which of `resting`'s pairs.
    let contact = |t: &Session, work: &mut GapWork, geometry: &ContactGeometry| -> Result<Option<(Gap, Option<usize>)>> {
        if let Some(g) = geometry.contact_gap(t, touch, work)? {
            return Ok(Some((g, None)));
        }
        if !resting.has_pairs() {
            return Ok(None);
        }
        let depths = resting.depths_but(t, &mut work.spent, budget, touch, unchanged)?;
        // Pairs their brackets prove deeper first, then those the brackets leave open. An
        // intersection that failed stops the sweep ("intersections") only when no pair is found.
        let pairs = || depths.iter().zip(&rest_depth).enumerate().filter_map(|(i, (d, start))| d.map(|d| (i, d, start, margin(i))));
        let mut deeper = pairs().find(|(_, d, start, margin)| d.lower > start.upper + margin).map(|(i, ..)| i);
        let mut failed = false;
        for (i, ..) in pairs().filter(|(_, d, start, margin)| d.lower <= start.upper + margin && d.upper > start.lower + margin) {
            if deeper.is_some() {
                break;
            }
            match passed_in(i, &t.doc) {
                Some(true) => deeper = Some(i),
                Some(false) => {}
                None => failed = true,
            }
        }
        if deeper.is_none() && failed {
            return Err(out_of_intersections());
        }
        let Some((i, (a, b))) = deeper.and_then(|i| resting.members(i).map(|m| (i, m))) else { return Ok(None) };
        // The penetration has already proved contact. Look for its position
        // with the remaining work and retain the stop when that work runs out.
        let at = match resting.only(i).gaps_within(t, touch, work) {
            Ok(gaps) => gaps.into_iter().next().map_or((Vec3::ZERO, Vec3::ZERO), |g| g.at),
            Err(error) if ran_out(&error).is_some() => (Vec3::ZERO, Vec3::ZERO),
            Err(error) => return Err(error),
        };
        Ok(Some((Gap { a, b, mm: 0.0, at, bodies: resting.pair_bodies(i).unwrap_or_default() }, Some(i))))
    };
    let out_of_time = || deadline.is_some_and(|d| web_time::Instant::now() >= d);
    // Where a pair touching at the start really begins to pass into the other. The sweep uses
    // `margin` for the first stop, as much as twice the chord when either body has a curved face
    // anywhere, which let a bolt resting on a block turn about 0.1 mm into it, or a fine screw a
    // whole turn without a stop (#30205). Their shared volume, worked out exactly, grows from the
    // first step that goes into the contact; a layer a touch deep across the smaller body's size,
    // more than at the start, is the least that counts.
    // `steps` are the placements the sweep reached clear, in order, from the start to `steps`'
    // last (the depth or gap stop, or where the sweep ended); `gap`, where the samples let go between
    // the earliest and the latest kept (`KEPT_STEPS`) were. The step the volume first grows in is
    // found among them, then halved, each try driven from its clear side as the bisection above (a
    // drive across many steps could put a closed loop on its other branch).
    // `None`: nothing found, so the first stop stands (the pair's faces are all flat;
    // no more volume at the end than at the start; an intersection failed
    // before the step was found; the step lies among the samples let go, where the last clear one
    // kept can be far short of it). Otherwise the stop, a placement found clear within that step,
    // with the budget that left it short of `refine`, if one did.
    // Set, with why, when a pair's onset is left unknown although its volume grew: an intersection
    // failed (or the cap on them ran out) before its step was found ("intersections"), or its step
    // lies among the samples let go ("samples"). Another pair's stop is then reported as cut short.
    let exact_failed: std::cell::Cell<Option<&'static str>> = std::cell::Cell::new(None);
    let unknown = |why: &'static str| {
        if exact_failed.get().is_none() {
            exact_failed.set(Some(why));
        }
    };
    // Why a search over the resting pairs did not check every one: the deadline (`by_time`, which
    // stopped it before a pair) or an onset left unknown. Either comes before a chosen onset's own
    // status, since the pair not checked could go in before it; with no onset, the stop (or the
    // sweep's end) was not checked against every pair.
    let cut_short = |by_time: bool| if by_time { Some("time") } else { exact_failed.get() };
    // With `budget_s` (`deadline`), lift the exact-intersection cap too: the deadline stops the
    // exact check before each pair and before each halving (#33065).
    let max_booleans = if deadline.is_some() { usize::MAX } else { MAX_EXACT_BOOLEANS };
    let mut booleans = max_booleans;
    let mut unchecked_pairs: Vec<UncheckedPair> = Vec::new();
    let mut exact_onset = |t: &mut Session,
                           i: usize,
                           steps: &[(Arc<Document>, f64)],
                           gap: Option<usize>,
                           cut_by_time: &mut bool,
                           unchecked: &mut Vec<UncheckedPair>|
     -> Result<Option<Onset>> {
        let (Some((a, b)), Some(first), Some(last)) = (resting.members(i), steps.first(), steps.last()) else { return Ok(None) };
        // As it started: its exact volume is the same at both ends.
        if resting.pair_chord(i) <= 0.0 || resting.turned_in_place(i, &first.0, &last.0, touch) {
            return Ok(None);
        }
        let pair = resting.only(i);
        let to_unchecked = |err: SharedVolumeError| match err {
            SharedVolumeError::Cap { bodies, .. } => UncheckedPair { a: a.1.clone(), b: b.1.clone(), bodies, why: "cap".into() },
            SharedVolumeError::Kernel { bodies, message } => UncheckedPair { a: a.1.clone(), b: b.1.clone(), bodies, why: message },
        };
        let mut shared = |doc: &Document| pair.shared_volume_checked(doc, &a.0, &b.0, &mut booleans, max_booleans);
        // A failure before the step is found leaves this pair's onset unknown (`exact_failed`); one
        // in the halving below only leaves it short, after a placement known clear.
        let at_start = match shared(&first.0) {
            Ok(v) => v,
            Err(err) => {
                unchecked.push(to_unchecked(err));
                unknown("intersections");
                return Ok(None);
            }
        };
        if out_of_time() {
            *cut_by_time = true;
            return Ok(None);
        }
        let at_end = match shared(&last.0) {
            Ok(v) => v,
            Err(err) => {
                unchecked.push(to_unchecked(err));
                unknown("intersections");
                return Ok(None);
            }
        };
        let size = resting.pair_size(i);
        let deeper = at_start + 1e-6 * size * size * size;
        if at_end <= deeper {
            return Ok(None);
        }
        // The first step the volume grows in: `steps[below]` clear, `steps[above]` not.
        let (mut below, mut above) = (0, steps.len().saturating_sub(1));
        let clear = |k: usize| steps.get(k).map(|(doc, v)| (doc.clone(), *v));
        while above.saturating_sub(below) > 1 {
            if out_of_time() {
                *cut_by_time = true;
                return Ok(None);
            }
            let mid = (below + above) / 2;
            let Some((doc, _)) = steps.get(mid) else {
                unknown("intersections");
                return Ok(None);
            };
            match shared(doc) {
                Ok(v) if v > deeper => above = mid,
                Ok(_) => below = mid,
                Err(err) => {
                    unchecked.push(to_unchecked(err));
                    unknown("intersections");
                    return Ok(None);
                }
            }
        }
        if gap == Some(below) {
            unknown("samples");
            return Ok(None);
        }
        let (Some(mut lo), Some(mut hi)) = (clear(below), clear(above)) else { return Ok(None) };
        for _ in 0..MAX_BISECTIONS {
            if pair.travel(&lo.0, &hi.0)? <= refine {
                return Ok(Some((lo.0, lo.1, None, None)));
            }
            if out_of_time() {
                return Ok(Some((lo.0, lo.1, Some("time"), None)));
            }
            let mid = (lo.1 + hi.1) / 2.0;
            t.doc = lo.0.clone();
            drive_to(t, mid)?;
            match shared(&t.doc) {
                Ok(v) if v > deeper => hi = (t.doc.clone(), mid),
                Ok(_) => lo = (t.doc.clone(), mid),
                Err(err) => return Ok(Some((lo.0, lo.1, Some("intersections"), Some(to_unchecked(err))))),
            }
        }
        Ok(Some((lo.0, lo.1, Some(OUT_OF_BISECTIONS), None)))
    };
    // Keep the earliest and latest reached poses for the exact onset search, only
    // while a pair with a curved face touches at the start.
    // (`rest_depth` has one depth per pair of bodies; `pair_count` counts pairs of parts.)
    let keep_steps = (0..rest_depth.len()).any(|i| resting.pair_chord(i) > 0.0);
    let mut early: Vec<(Arc<Document>, f64)> = vec![(t.doc.clone(), from)];
    let mut late: std::collections::VecDeque<(Arc<Document>, f64)> = std::collections::VecDeque::new();
    let mut let_go = false;
    // The placements to search, ending at `end`, and where samples were let go.
    let reached_steps =
        |early: &[(Arc<Document>, f64)], late: &std::collections::VecDeque<(Arc<Document>, f64)>, let_go: bool, end: (Arc<Document>, f64)| {
            let steps: Vec<_> = early.iter().chain(late).cloned().chain(std::iter::once(end)).collect();
            (steps, let_go.then_some(early.len().saturating_sub(1)))
        };

    let (mut lo_doc, mut lo_v): (Arc<Document>, f64) = (t.doc.clone(), from);
    let mut stop: Option<(f64, Stop)> = None;
    // Where the exact search moved the stop to (`exact_onset`).
    let mut refined_to: Option<f64> = None;
    // The sweep's direction: an earlier value is one `sign` puts lower.
    let sign = (to - from).signum();
    let budget_stop = |v: f64| Some((v, Stop::Other(Why::Budget)));
    'sweep: {
        if within(record(&t, from, &mut work, &geometry), &mut ran)?.is_none() {
            stop = budget_stop(from);
            break 'sweep;
        }
        for target in targets {
            if out_of_time() {
                (ran, stop) = (Some("time"), budget_stop(lo_v));
                t.doc = lo_doc.clone();
                break 'sweep;
            }
            let (r, _) = drive_to(&mut t, target)?;
            let v = reached(&t);
            let Some(found) = within(contact(&t, &mut work, &geometry), &mut ran)? else {
                stop = budget_stop(lo_v);
                t.doc = lo_doc.clone();
                break 'sweep;
            };
            if let Some((mut hit, mut resting_pair)) = found {
                // Halve the bracket from the last clear value until no part moves more than
                // `refine` across it; each try is driven from the clear side, so loops keep their
                // branch. A budget running out here leaves the contact found, less refined.
                let (mut hi_doc, mut hi_v) = (t.doc.clone(), v);
                for _ in 0..MAX_BISECTIONS {
                    if geometry.travel(&lo_doc, &hi_doc)? <= refine {
                        break;
                    }
                    if out_of_time() {
                        ran = Some("time");
                        break;
                    }
                    let mid = (lo_v + hi_v) / 2.0;
                    t.doc = lo_doc.clone();
                    drive_to(&mut t, mid)?;
                    match within(contact(&t, &mut work, &geometry), &mut ran)? {
                        Some(Some((h, p))) => (hi_doc, hi_v, hit, resting_pair) = (t.doc.clone(), mid, h, p),
                        Some(None) => (lo_doc, lo_v) = (t.doc.clone(), mid),
                        None => break,
                    }
                }
                if ran.is_none() && geometry.travel(&lo_doc, &hi_doc)? > refine {
                    ran = Some(OUT_OF_BISECTIONS);
                }
                // The pair the meshes caught is not always the first to go in: of the pairs
                // touching at the start, the one whose exact onset comes first stops it, also when
                // the meshes caught a pair that was not touching. Searched: the caught pair first
                // (the cap on intersections serves it), then each other pair whose parts moved
                // relative to each other (`pair_moved`, from their placements: parts fixed to each
                // other need no intersection). Pairs whose faces are all flat need none either
                // (`exact_onset`), so they never count as cut off. A deadline that leaves the
                // search undone, or cuts it short, is reported: the meshes' stop then stands
                // unrefined, or another pair may go in first.
                let mut onset: Option<(usize, Onset)> = None;
                exact_failed.set(None);
                let mut cut_by_time = false;
                if lo_v != from && keep_steps {
                    let (placements, gap) = reached_steps(&early, &late, let_go, (lo_doc.clone(), lo_v));
                    let start = placements.first().map(|(doc, _)| doc.clone());
                    let moved = |j: usize| start.as_ref().is_none_or(|start| resting.pair_moved(j, start, &lo_doc));
                    let candidates: Vec<usize> = resting_pair
                        .into_iter()
                        .chain((0..rest_depth.len()).filter(|&j| Some(j) != resting_pair && moved(j)))
                        .filter(|&j| resting.pair_chord(j) > 0.0)
                        .collect();
                    if !candidates.is_empty() && out_of_time() {
                        cut_by_time = true;
                    } else if !candidates.is_empty() {
                        for j in candidates {
                            if out_of_time() {
                                cut_by_time = true;
                                break;
                            }
                            if let Some(o) = exact_onset(&mut t, j, &placements, gap, &mut cut_by_time, &mut unchecked_pairs)?
                                && onset.as_ref().is_none_or(|(_, first)| (o.1 - first.1) * sign < 0.0)
                            {
                                onset = Some((j, o));
                            }
                            if cut_by_time {
                                break;
                            }
                        }
                    }
                }
                // The meshes' bracket not halved to `refine` ("bisections") says less than a pair
                // left unchecked, and nothing once an exact onset has replaced that bracket.
                let open = ran.is_none() || ran == Some(OUT_OF_BISECTIONS);
                if let Some((j, (doc, v, short, short_pair))) = onset {
                    (lo_doc, lo_v, refined_to) = (doc, v, Some(v));
                    if open {
                        ran = cut_short(cut_by_time).or(short);
                    }
                    if let Some(pair) = short_pair {
                        unchecked_pairs.push(pair);
                    }
                    // That pair, and where it is nearest there: with no cutoff and a work count of
                    // its own (one pair, within the budget), so it is found even when the sweep's
                    // work ran out.
                    t.doc = lo_doc.clone();
                    if let (Some((a, b)), Some(bodies)) = (resting.members(j), resting.pair_bodies(j)) {
                        (hit.a, hit.b, hit.bodies) = (a, b, bodies);
                        if let Some(g) = onset_gap(&resting, j, &t, &mut work, budget) {
                            hit.at = g.at;
                        }
                    }
                } else if open && let Some(why) = cut_short(cut_by_time) {
                    ran = Some(why);
                }
                t.doc = lo_doc.clone();
                let at = (hit.at.0 + hit.at.1) * 0.5;
                let (a_part, b_part) = (place(&geometry, hit.bodies.0), place(&geometry, hit.bodies.1));
                stop = Some((
                    lo_v,
                    Stop::Contact { a: hit.a.1, b: hit.b.1, at: [at.x, at.y, at.z], a_part: Box::new(a_part), b_part: Box::new(b_part) },
                ));
                break 'sweep;
            }
            // (The drive on toward `to` past a limit stays where the last sample was.) Clear
            // here, so a budget running out measuring its gaps stops the sweep here.
            if (v - lo_v).abs() > 1e-12 && within(record(&t, v, &mut work, &geometry), &mut ran)?.is_none() {
                stop = budget_stop(v);
                break 'sweep;
            }
            if r["stopped_by_loop"].is_object() {
                stop = Some((v, Stop::Other(Why::Loop)));
                break 'sweep;
            }
            if (v - target).abs() > 1e-9 {
                stop = Some((v, Stop::Other(Why::Limit)));
                break 'sweep;
            }
            (lo_doc, lo_v) = (t.doc.clone(), v);
            if keep_steps {
                if early.len() < KEPT_STEPS / 2 {
                    early.push((lo_doc.clone(), lo_v));
                } else {
                    if late.len() >= KEPT_STEPS / 2 {
                        let _ = late.pop_front();
                        let_go = true;
                    }
                    late.push_back((lo_doc.clone(), lo_v));
                }
            }
        }
        if cut {
            (ran, stop) = (Some(cut_by), budget_stop(lo_v));
        }
    }
    // A sweep clear to its end (or to a limit or a loop) may still have gone into
    // a part it touched at the start by less than their margin all the way: a fine screw turned a
    // whole turn. The exact volume where it ended tells.
    // Only pairs whose depth bracket permits an increase are candidates, so most sweeps make
    // no intersection here. A flat pair needs no intersection. A deadline
    // or work cap that leaves a pair unchecked is reported: the sweep's end was not checked against
    // every pair.
    let checks_end = keep_steps && refined_to.is_none() && matches!(stop, None | Some((_, Stop::Other(Why::Limit | Why::Loop))));
    let depths = if checks_end { within(resting.depths_but(&t, &mut work.spent, budget, touch, unchanged), &mut ran)? } else { None };
    if let Some(depths) = depths {
        let end = (t.doc.clone(), reached(&t));
        let (placements, gap) = reached_steps(&early, &late, let_go, end);
        let candidates: Vec<usize> = depths
            .iter()
            .zip(&rest_depth)
            .enumerate()
            .filter(|(i, (depth, start))| {
                depth.is_some_and(|d| d.upper > start.lower + touch) && resting.pair_chord(*i) > 0.0 && !unbounded_inside(*i)
            })
            .map(|(i, _)| i)
            .collect();
        // Of those, the one whose exact onset comes first in the sweep's direction stops it.
        let mut onset: Option<(usize, Onset)> = None;
        exact_failed.set(None);
        let mut cut_by_time = false;
        for i in candidates {
            if out_of_time() {
                cut_by_time = true;
                break;
            }
            if let Some(o) = exact_onset(&mut t, i, &placements, gap, &mut cut_by_time, &mut unchecked_pairs)?
                && onset.as_ref().is_none_or(|(_, first)| (o.1 - first.1) * sign < 0.0)
            {
                onset = Some((i, o));
            }
            if cut_by_time {
                break;
            }
        }
        if let Some((i, (doc, v, short, short_pair))) = onset
            && let (Some((a, b)), Some(bodies)) = (resting.members(i), resting.pair_bodies(i))
        {
            t.doc = doc;
            // Where that pair is nearest: with no cutoff and a work count of its own (one pair,
            // within the budget), so it is found even when the sweep's work ran out.
            let at = onset_gap(&resting, i, &t, &mut work, budget).map_or(Vec3::ZERO, |g| (g.at.0 + g.at.1) * 0.5);
            let (a_part, b_part) = (place(&resting, bodies.0), place(&resting, bodies.1));
            stop = Some((v, Stop::Contact { a: a.1, b: b.1, at: [at.x, at.y, at.z], a_part: Box::new(a_part), b_part: Box::new(b_part) }));
            refined_to = Some(v);
            if ran.is_none() {
                ran = cut_short(cut_by_time).or(short);
            }
            if let Some(pair) = short_pair {
                unchecked_pairs.push(pair);
            }
        } else if ran.is_none() {
            ran = cut_short(cut_by_time);
        }
    }
    // Samples the meshes found clear past where the exact volume stops it are not clear.
    if let Some(end) = refined_to.map(shown) {
        samples.retain(|x| (x.value - end) * sign <= 1e-9);
    }
    let pairs = geometry.pair_count() + resting.pair_count();
    let mut turning: Vec<[String; 2]> = Vec::new();
    for (a, b) in left_out.into_inner().into_iter().enumerate().filter(|(_, every)| *every == Some(true)).filter_map(|(i, _)| resting.members(i)) {
        if !turning.iter().any(|[x, y]| (*x == a.1 && *y == b.1) || (*x == b.1 && *y == a.1)) {
            turning.push([a.1, b.1]);
        }
    }
    if !report_gaps {
        work.accuracy.error = work.accuracy.error.max(geometry.gap_precision());
    }
    Ok(Swept {
        stop,
        last_checked: lo_v,
        samples,
        nearest,
        touching: touching_names,
        touching_parts,
        turning,
        ran_out: ran,
        unchecked_pairs,
        overlapping: overlapping.into_values().collect(),
        pairs,
        gap_accuracy: work.accuracy,
        given_up: work.given_up,
        doc: t.doc,
    })
}

/// Locate an already proved contact independently of the sweep's work count.
fn onset_gap(geometry: &ContactGeometry, i: usize, s: &Session, sweep: &mut GapWork, budget: usize) -> Option<Gap> {
    let mut work = GapWork::after(std::mem::take(&mut sweep.given_up), budget);
    let gaps = geometry.only(i).gaps_within(s, f64::INFINITY, &mut work);
    sweep.accuracy.include(work.accuracy);
    sweep.given_up = work.given_up;
    gaps.ok()?.into_iter().next()
}

/// `Ok(Some(x))`, or `Ok(None)` where a work cap ran out: `ran` then names it.
fn within<T>(r: Result<T>, ran: &mut Option<&'static str>) -> Result<Option<T>> {
    match r {
        Ok(x) => Ok(Some(x)),
        Err(e) => match ran_out(&e) {
            Some(budget) => {
                *ran = Some(budget);
                Ok(None)
            }
            None => Err(e),
        },
    }
}

/// A sweep a work cap stopped before it checked anything: at `from`.
fn unchecked(from: f64, ran: Option<&'static str>, geometry: &ContactGeometry, work: GapWork, doc: Arc<Document>) -> Swept {
    let GapWork { accuracy: mut gap_accuracy, given_up, .. } = work;
    gap_accuracy.error = gap_accuracy.error.max(geometry.gap_precision());
    Swept {
        stop: Some((from, Stop::Other(Why::Budget))),
        last_checked: from,
        samples: Vec::new(),
        nearest: BTreeMap::new(),
        touching: Vec::new(),
        touching_parts: Vec::new(),
        turning: Vec::new(),
        ran_out: ran,
        unchecked_pairs: Vec::new(),
        overlapping: Vec::new(),
        pairs: geometry.pair_count(),
        gap_accuracy,
        given_up,
        doc,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_found_beyond_an_unfinished_limit_is_not_a_limit_at_the_clear_value() {
        let s = Session::default();
        let geometry = ContactGeometry::of_sets(&s, &[]).unwrap();
        let mut sweep = unchecked(0.0, Some("work"), &geometry, GapWork::new(0), s.doc.clone());
        let contact = Stop::Contact { a: "Moving".into(), b: "Fixed".into(), at: [0.0, 0.0, 10.0], a_part: Box::default(), b_part: Box::default() };
        sweep.stop = Some((0.0, contact.clone()));
        assert_eq!(sweep.limit_stop(), Some((0.0, Stop::Other(Why::Budget))));
        sweep.stop = Some((-1.99, contact.clone()));
        for finished in [None, Some(OUT_OF_BISECTIONS)] {
            sweep.ran_out = finished;
            assert_eq!(sweep.limit_stop(), Some((-1.99, contact.clone())), "{finished:?}");
        }
    }

    #[test]
    fn budget_s_lifts_the_fallback_intersection_cap() {
        use solidcraft_derive::json;

        let mut s = Session::default();
        for (name, corner) in [("Wall", [0.0, 0.0, 0.0]), ("Slide", [100.0, 20.0, 20.0])] {
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({"name": name, "grounded": false})).unwrap();
            s.execute("solid.box", &json!({"length": 100.0, "width": 100.0, "height": 100.0, "corner": corner})).unwrap();
        }
        let at = json!({"occurrence": 0, "point": [0, 0, 0], "z": [1, 0, 0]});
        s.execute("joint.as_built", &json!({"type": "slider", "a": 0, "b": "Slide", "at": at, "name": "Rail"})).unwrap();
        let id = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").unwrap().id;
        let geometry = ContactGeometry::of_sets(&s, &[]).unwrap();
        let touch = 100.0 * 3.0_f64.sqrt() * 1e-6;

        // Without `budget_s` (`deadline: None`), `fallback_cap: 1` runs out on the first undecided
        // sample (`at_start` + `volume_at` need 2 fallback intersections) and stops on `"intersections"`.
        let capped = Sweep {
            id,
            index: 0,
            from: 0.0,
            to: -3.0 * touch,
            step: Some(0.5 * touch),
            refine: 1e-3,
            report_gaps: false,
            budget: MAX_WORK,
            fallback_cap: 1,
            deadline: None,
            free: false,
        };
        let without_budget = run(&s, geometry.clone(), capped, GivenUp::new(), "joint.sweep").unwrap();
        assert_eq!(without_budget.ran_out, Some("intersections"));
        assert!(matches!(without_budget.stop, Some((_, Stop::Other(Why::Budget)))));

        // With `budget_s` (`deadline: Some(..)`), the fallback intersection cap is lifted so the
        // same sweep completes and finds the contact instead of stopping on `"intersections"`.
        let timed = Sweep { budget: usize::MAX, deadline: Some(web_time::Instant::now() + std::time::Duration::from_secs(60)), ..capped };
        let with_budget = run(&s, geometry, timed, GivenUp::new(), "joint.sweep").unwrap();
        assert_eq!(with_budget.ran_out, None);
        assert!(matches!(with_budget.stop, Some((_, Stop::Contact { .. }))));
    }
}
