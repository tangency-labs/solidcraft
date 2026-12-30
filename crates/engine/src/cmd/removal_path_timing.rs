//! `inspect.motion_timing` (#44140): whether parts that move at the same time keep clear of each
//! other, on one clock, and `inspect.find_motion_delay`, a bounded search for when one of them may
//! start.
//!
//! What moves by itself is a [`Mover`]: parts carried along a route as in [`super`], or what a joint
//! or a study moves. A schedule gives each its times ([`Timeline`]). The clock is cut wherever one of
//! them starts or ends a leg, so that in a [`Piece`] each goes on in one way at one pace or rests. A
//! piece is one sweep of [`super::super::between`] with a way for each mover: a pair of two that move
//! comes nearer by no more than both of them go, so what lies between two positions is known as it is
//! for one.
//!
//! A joint that is driven has such a way too where it turns or slides what it carries as one: the way
//! about or along its own axis is held against what the joint solver makes of it ([`carried_by`]).
//! Where a closed loop or a motion link has a say, or a study is played, there is no such way. Then all
//! joints are solved together, from one time of the clock to the next ([`Solved`]), and the pairs of
//! what they move are known at those times only: a schedule with one is `sampled` at best.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use cad_geom::rigid_way::Way;
use serde_json::{Value, json};
use solidcraft_doc::joints::{Joint, occurrence_world, transform_mismatch};
use solidcraft_doc::motion::{MotionStudy, StudyKey};
use solidcraft_doc::{Document, IDENTITY, Mat, mat_inverse, mat_mul};
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::watch::cancelled;

use super::super::super::CommandSpec;
use super::super::super::joints::active_joint_values;
use super::super::super::motion::{drive_with_contact, keyed, resolve_study, study_index, values_at};
use super::{
    Allows, Carried, Check, First, Followed, HELD, Kept, Leg, Motion, Planned, Reached, Settings, Sweep, TOO_MANY_UNKNOWN, Together, above, against,
    allows, bad, carry, hash_legs, hash_pairs, joint_id, may_leave_the_course, named, not_checked, placement_pose, runs_into, short, stands,
    sweep_of, tried, why,
};
use crate::schema::motion_analysis::DeclaredPair;
use crate::schema::motion_timing::{
    Clash, Condition, DEFAULT_SAMPLES, DelayOutcome, DelayTried, FindMotionDelayParams, FoundMotionDelay, Interval, JointAt, MAX_DELAYS, MAX_MOVERS,
    MAX_SAMPLES, MAX_SCHEDULES, MAX_SECONDS, MAX_VALUES, MIN_LEG_S, MotionTiming, MotionTimingParams, Mover, MoverInfo, MovingLeg, NearestInTime,
    PartAt, Schedule, ScheduleResult, TimedPose, Timing, TimingOutcome, UnsettledTime,
};
use crate::schema::removal_path::{LegUnit, MAX_BASIS, MovedPart, NamedJoint};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "inspect.motion_timing";
const FIND: &str = "inspect.find_motion_delay";
const CONTRACT: TypedContract<MotionTimingParams> = TypedContract::new();
const FIND_CONTRACT: TypedContract<FindMotionDelayParams> = TypedContract::new();

pub(super) const COMMAND: CommandSpec = CommandSpec::new(CMD, "Check Motion Timing", crate::checked!("inspect.motion_timing", motion_timing))
    .icon("interference")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<MotionTiming>)
    .params(
        "movers: [{name, and one of: occurrences: [id|name] with route: [waypoints as inspect.removal_path takes them]; joint: id|name with values: [degrees or mm] (driven to them one after the other from where it is), index?, within?: [lowest, highest] (the travel allowed, besides the joint's limits); study: id|name (played once); durations?: [seconds, one for each leg]}] (1 to 8, each moves by itself; grounded parts are refused); \
         schedules?: [{name?, timing: [{mover: name, start?: seconds (its delay), after?: name (starts once that one is done), dwell?: [seconds after each leg], durations?: [seconds], park_at?: value (of a joint: held there, not moved; rejected outside its travel), park_after?: legs (of a route: held where these leave it; rejected where a joint does not let it stand there)}]}] (1 to 20 alternatives on one clock each; default: all start at 0); \
         sample_step?: seconds (between two solves, for a motion only the joint solver tells; default a hundredth of the schedule); against?, exclude_pairs?, release?, clearance?, gap_tolerance?, budget_s?: as inspect.removal_path; basis?: string (of an earlier reply: only says whether it still holds) \
         → schedules: [{name, result: free (at every time, between those measured too) | blocked | sampled (clear at the times measured only: not a free way) | undecided | rejected (with rejected: why), duration, \
         blocked_by: {at (seconds), clear_to, a?, b?, movers: [name], joint?: {id, name}, exact?, reason, pose: {at (seconds: clear_to where a joint is in the way), joints: [{id, name, values}], occurrences: [{id, name, moved: {position, axis, angle_deg, matrix}}]}} or null, \
         intervals: [{from, to, moving: [{mover, leg}], result (or not_played), sample_step?, min_clearance?}] (what was checked), min_clearance: {distance, at_least, a, b, at, from?, to?, exact} or null, unsettled: [{from, to, a?, b?, joint?, reason}], unsettled_more?, unchecked?: [{a, b, reason}], \
         conditions?: [{mover, joint?, value?, unit?, reason}] (what has to be held for the result to count; the design is not changed)}]; holds?: bool (with basis); movers: [{name, occurrences: [{id, name}], joint?, kept_joints?, followed: bool}]; released_joints?; intended?; checked; basis; measurements; elapsed_ms. \
         Played on a copy: neither the design nor its undo steps change",
    );

pub(super) const FIND_COMMAND: CommandSpec =
    CommandSpec::new(FIND, "Find Motion Delay", crate::checked!("inspect.find_motion_delay", find_motion_delay))
        .icon("interference")
        .noundo()
        .read_only()
        .contract(&FIND_CONTRACT)
        .output(output_schema_for::<FoundMotionDelay>)
        .params(
            "movers: as inspect.motion_timing; delayed: name (the mover whose start is looked for); from?: seconds (default 0); to: seconds; step: seconds above 0 (the delays from, from + step … up to to are tried, at most 1000); \
             timing?: [as in a schedule of inspect.motion_timing] (of the others, and the dwell and durations of the delayed one); sample_step?, against?, exclude_pairs?, release?, clearance?, gap_tolerance?: as there; budget_s?: seconds (default 60, 10 in a browser; one delay takes a tenth of it at most) \
             → result: found | undecided (none of the delays tried is known to be free: there may be one all the same); earliest: seconds or null; free: [[first, last]] (runs of delays that are each free; between two of them nothing was checked); tried: [{start, result, at?, a?, b?}]; not_tried?; \
             schedule (with earliest, as inspect.motion_timing tells it) or null; movers; released_joints?; intended? (of that schedule); checked; measurements; elapsed_ms. \
             On a copy: neither the design nor its undo steps change",
        );

/// One delay takes this part of the search's time at most.
const DELAY_SHARE: u32 = 10;
/// Where between two values of a joint its way is looked at: not in the middle, where a turn there and
/// back would hide.
const PROBE: f64 = 0.37;
/// In how many steps the joints are brought from where the design has them to where the clock starts.
const APPROACH: usize = 24;
/// Two times nearer than this are one (s).
const SAME_TIME: f64 = 1e-9;
/// Most stretches a schedule lists as unsettled.
const MAX_UNSETTLED: usize = 100;
/// What the `basis` of a reply starts with. It is raised with a change to what a check finds.
const BASIS_VERSION: &str = "mt1";

/// The value of a joint that is driven.
#[derive(Clone)]
struct Driven {
    joint: NamedJoint,
    index: usize,
    unit: LegUnit,
    /// The value it has in the design, then those it is driven to (degrees or mm).
    values: Vec<f64>,
    /// The travel it is allowed.
    travel: [f64; 2],
}

impl Driven {
    fn start(&self) -> f64 {
        self.values.first().copied().unwrap_or(0.0)
    }

    fn allowed(&self, x: f64) -> bool {
        let [lo, hi] = self.travel;
        x >= lo - SAME_TIME && x <= hi + SAME_TIME
    }

    /// `x` in the units a joint keeps.
    fn kept(&self, x: f64) -> f64 {
        if self.unit == LegUnit::Degrees { x.to_radians() } else { x }
    }

    /// Why it may not be at `x`, after what it is about.
    fn outside(&self, x: f64) -> String {
        let (unit, [lo, hi]) = (in_words(self.unit), self.travel.map(short));
        format!("the joint {} may not be at {} {unit}: its travel goes from {lo} to {hi}", self.joint.name, short(x))
    }
}

fn in_words(unit: LegUnit) -> &'static str {
    match unit {
        LegUnit::Mm => "mm",
        LegUnit::Degrees => "degrees",
    }
}

/// How the parts of a mover go.
enum Goes {
    /// Carried as one along legs that are known. Those of a joint go along or about its axis, `way`
    /// for each unit of its value.
    Carried {
        parts: Arc<[Carried]>,
        legs: Vec<Planned>,
        driven: Option<(Driven, Way)>,
    },
    /// Where its parts are, only a solve of the joints tells.
    Joint(Driven),
    Study(Box<MotionStudy>),
}

/// Something that moves by itself.
struct Moves {
    name: String,
    occurrences: Vec<MovedPart>,
    /// Every occurrence that is placed elsewhere when it moves.
    ids: BTreeSet<u64>,
    goes: Goes,
    kept: Vec<Kept>,
    /// The values of the joints of `kept` where the route starts and after each leg.
    values: Vec<Reached>,
    /// How far each joint of `kept` lets each leg go.
    allowed: Vec<Vec<(NamedJoint, Allows)>>,
    durations: Option<Vec<f64>>,
}

impl Moves {
    fn legs(&self) -> usize {
        match &self.goes {
            Goes::Carried { legs, .. } => legs.len(),
            Goes::Joint(driven) => driven.values.len().saturating_sub(1),
            Goes::Study(_) => 1,
        }
    }

    fn driven(&self) -> Option<&Driven> {
        match &self.goes {
            Goes::Carried { driven, .. } => driven.as_ref().map(|(driven, _)| driven),
            Goes::Joint(driven) => Some(driven),
            Goes::Study(_) => None,
        }
    }

    /// The values it drives: of which joint, and which of that.
    fn drives(&self) -> BTreeSet<(u64, usize)> {
        match &self.goes {
            Goes::Study(study) => keyed(study),
            _ => self.driven().map(|driven| (driven.joint.id, driven.index)).into_iter().collect(),
        }
    }

    fn solved(&self) -> bool {
        !matches!(self.goes, Goes::Carried { .. })
    }

    fn info(&self) -> MoverInfo {
        MoverInfo {
            name: self.name.clone(),
            occurrences: self.occurrences.clone(),
            joint: self.driven().map(|driven| driven.joint.clone()),
            kept_joints: self.kept.iter().map(|kept| kept.named.clone()).collect(),
            followed: !self.solved(),
        }
    }

    /// The value of its joint at `at`.
    fn value(&self, at: State) -> Option<f64> {
        let driven = self.driven()?;
        let value = |k: usize| driven.values.get(k).or(driven.values.last()).copied().unwrap_or(0.0);
        Some(match at {
            State::Parked(x) => x,
            State::Rests(done) => value(done),
            State::On(leg, part) => value(leg) + (value(leg + 1) - value(leg)) * part,
        })
    }

    /// The values that joint `i` of `kept` has at `at`, with the turns of the legs before. `None` where it
    /// does not hold or they are not known.
    fn held_at(&self, set: &Settings, i: usize, kept: &Kept, at: State, until: web_time::Instant) -> Result<Option<Vec<f64>>> {
        let Goes::Carried { parts, legs, .. } = &self.goes else { return Ok(None) };
        let after = |k: usize| self.values.get(k).and_then(|values| values.get(i)?.clone());
        let (k, part) = match at {
            State::On(k, part) => (k, part),
            State::Rests(done) => return Ok(after(done)),
            State::Parked(_) => return Ok(None),
        };
        let (Some(leg), Some(start)) = (legs.get(k), after(k)) else { return Ok(None) };
        let on = Leg { parts: parts.clone(), before: leg.before, way: leg.way };
        Ok(allows((&set.doc, &set.model), kept, &on, Some(&start), [0.0, leg.length * part], leg.unit, until)?.1)
    }

    /// Whether the joints of `kept` let it stay where its route has it after `done` legs. Before the first it is
    /// where the design has it.
    fn stays(&self, set: &Settings, done: usize) -> Vec<(NamedJoint, Allows)> {
        let (Goes::Carried { parts, .. }, Some(moved)) = (&self.goes, self.moved(State::Rests(done)).filter(|_| done > 0)) else {
            return Vec::new();
        };
        let values = self.values.get(done).map(Vec::as_slice).unwrap_or_default();
        let after = |i: usize| values.get(i).and_then(Option::as_deref);
        let joints = self.kept.iter().enumerate();
        joints.map(|(i, kept)| (kept.named.clone(), stands((&set.doc, &set.model), kept, parts, &moved, after(i)))).collect()
    }

    /// What its parts have been moved by in the world at `at`, where that is known without a solve.
    fn moved(&self, at: State) -> Option<Mat> {
        let Goes::Carried { legs, driven, .. } = &self.goes else { return None };
        match at {
            State::Parked(x) => driven.as_ref().and_then(|(driven, way)| way.placement(x - driven.start())),
            State::Rests(done) => Some(done.checked_sub(1).and_then(|k| legs.get(k)).map_or(IDENTITY, |leg| leg.after)),
            State::On(k, part) => legs.get(k).and_then(|leg| Some(mat_mul(&leg.way.placement(leg.length * part)?, &leg.before))),
        }
    }
}

/// Where a mover is on its way.
#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Its joint is held at this value.
    Parked(f64),
    /// It rests after this many legs.
    Rests(usize),
    /// It has done this part of this leg.
    On(usize, f64),
}

/// A leg on the clock.
#[derive(Clone, Copy)]
struct Span {
    from: f64,
    to: f64,
}

/// When one mover moves.
#[derive(Clone)]
struct Timeline {
    legs: Vec<Span>,
    /// It does not move, and is held here.
    parked: Option<State>,
    /// When it is done, its last wait included.
    done: f64,
}

impl Timeline {
    /// Where the mover is at `t`; where a leg ends as another starts, on the one that starts.
    fn at(&self, t: f64) -> State {
        if let Some(parked) = self.parked {
            return parked;
        }
        let started = self.legs.iter().rposition(|leg| leg.from <= t);
        match started.and_then(|k| Some((k, self.legs.get(k)?))) {
            None => State::Rests(0),
            Some((k, leg)) if t >= leg.to => State::Rests(k + 1),
            Some((k, leg)) => State::On(k, (t - leg.from) / (leg.to - leg.from)),
        }
    }

    /// The leg it is on throughout `piece`.
    fn leg_in(&self, piece: &Piece) -> Option<(usize, Span)> {
        let middle = (piece.from + piece.to) / 2.0;
        self.legs.iter().copied().enumerate().find(|(_, leg)| leg.from <= middle && middle < leg.to)
    }
}

/// A stretch of the clock in which every mover goes on in one way or rests.
#[derive(Clone, Copy)]
struct Piece {
    from: f64,
    to: f64,
}

/// The pieces of the clock that `timelines` make.
fn pieces(timelines: &[Timeline]) -> Vec<Piece> {
    let mut times: Vec<f64> = timelines.iter().flat_map(|t| t.legs.iter().flat_map(|leg| [leg.from, leg.to]).chain([t.done])).chain([0.0]).collect();
    times.sort_by(f64::total_cmp);
    times.dedup_by(|b, a| *b - *a <= SAME_TIME);
    let all: Vec<Piece> = times.windows(2).filter_map(|two| Some(Piece { from: *two.first()?, to: *two.last()? })).collect();
    if all.is_empty() { vec![Piece { from: 0.0, to: 0.0 }] } else { all }
}

/// Where the joint solver has the parts at one time.
struct SolvedAt {
    time: f64,
    /// The occurrences it has moved, in their parents.
    to: Arc<HashMap<u64, Mat>>,
    /// The joints' values.
    values: Vec<(u64, Vec<f64>)>,
}

/// Why the solver did not go on.
struct Ended {
    /// The last time it reached.
    clear_to: f64,
    /// The time it did not reach.
    at: f64,
    /// The joint that does not go on. `None`: it is not known whether they do.
    joint: Option<NamedJoint>,
    reason: String,
}

/// Every joint that is only solved, over a schedule, each time solved from the one before.
#[derive(Default)]
struct Solved {
    at: Vec<SolvedAt>,
    moved: BTreeSet<u64>,
    ended: Option<Ended>,
}

/// Bodies that move as one.
struct Set {
    movers: Vec<usize>,
    bodies: Vec<String>,
    solved: bool,
}

/// A call as it was asked for.
struct Call {
    set: Settings,
    /// The design as its joints are solved: those released are apart, and contact sets stop nothing.
    base: Session,
    movers: Vec<Moves>,
    others: Vec<String>,
    released: Vec<NamedJoint>,
    sample_step: Option<f64>,
}

/// The part `p[key]`, read as a `T`.
fn typed<T: serde::de::DeserializeOwned>(p: &Value, key: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| bad(CMD, format!("`{key}`: {e}"))),
    }
}

/// The number `p[key]`, above 0 unless `zero`, and at most [`MAX_SECONDS`].
fn seconds(p: &Value, key: &str, zero: bool) -> Result<Option<f64>> {
    match typed::<f64>(p, key)? {
        Some(x) if !x.is_finite() || x > MAX_SECONDS || x < 0.0 || (x == 0.0 && !zero) => {
            Err(bad(CMD, format!("`{key}` must be a number of seconds {} and at most {MAX_SECONDS}", if zero { "from 0" } else { "above 0" })))
        }
        x => Ok(x),
    }
}

fn motion_timing(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    // Off a copy, as `inspect.removal_path` does: what a drag or a preview shows is not the design.
    let reply = check(&s.scratch(), p, started).map_err(|e| bad(CMD, why(e)))?;
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

fn check(s: &Session, p: &Value, started: web_time::Instant) -> Result<MotionTiming> {
    let earlier: Option<String> = typed(p, "basis")?;
    if earlier.as_ref().is_some_and(|basis| basis.len() > MAX_BASIS) {
        return Err(bad(CMD, "`basis` must be the `basis` of an earlier reply"));
    }
    let schedules: Vec<Schedule> = typed(p, "schedules")?.unwrap_or_else(|| vec![Schedule::default()]);
    if schedules.is_empty() || schedules.len() > MAX_SCHEDULES {
        return Err(bad(CMD, format!("`schedules` must list 1 to {MAX_SCHEDULES}")));
    }
    let call = Call::read(s, p, &schedules, started)?;
    let timed: Vec<std::result::Result<Vec<Timeline>, String>> = schedules.iter().map(|k| call.timelines(&k.timing)).collect::<Result<_>>()?;
    let basis = call.basis(s, p);
    let mut reply = MotionTiming {
        schedules: Vec::new(),
        holds: earlier.as_ref().map(|earlier| basis.as_ref() == Some(earlier)),
        movers: call.movers.iter().map(Moves::info).collect(),
        released_joints: call.released.clone(),
        intended: Vec::new(),
        checked: String::new(),
        basis,
        measurements: 0,
        elapsed_ms: 0.0,
        param_warnings: Vec::new(),
    };
    if let Some(holds) = reply.holds {
        reply.checked = if holds {
            "Nothing was checked: the call and everything in the design that the earlier reply depends on are as they were.".to_string()
        } else {
            "Nothing was checked: the call, or something in the design that the earlier reply depends on, has changed, so it no longer holds. Check again."
                .to_string()
        };
    } else {
        let until = started + call.set.budget;
        let mut sweep = call.sweep(until);
        for (k, (schedule, timed)) in schedules.iter().zip(timed).enumerate() {
            let name = schedule.name.clone().unwrap_or_else(|| format!("schedule {}", k + 1));
            let now = web_time::Instant::now();
            let share = u32::try_from(schedules.len() - k).unwrap_or(1);
            sweep.until = Some(now + until.saturating_duration_since(now) / share);
            let played = call.play(s, &mut sweep, name, timed)?;
            reply.measurements += played.measurements;
            for pair in played.intended {
                if !reply.intended.iter().any(|known| (&known.a, &known.b) == (&pair.a, &pair.b)) {
                    reply.intended.push(pair);
                }
            }
            reply.schedules.push(played.result);
        }
        reply.checked = call.checked(&reply.schedules);
        reply.checked.push_str(&not_checked(&sweep, &reply.intended));
    }
    reply.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(reply)
}

fn find_motion_delay(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    let reply = search(&s.scratch(), p, started).map_err(|e| bad(FIND, why(e)))?;
    serde_json::to_value(reply).map_err(|e| bad(FIND, e.to_string()))
}

fn search(s: &Session, p: &Value, started: web_time::Instant) -> Result<FoundMotionDelay> {
    let from = seconds(p, "from", true)?.unwrap_or(0.0);
    let to = seconds(p, "to", true)?.ok_or_else(|| bad(CMD, "`to` must be the last delay to try, in seconds"))?;
    let step = seconds(p, "step", false)?.ok_or_else(|| bad(CMD, "`step` must be the seconds from one delay to the next"))?;
    if to < from {
        return Err(bad(CMD, "`to` must not be below `from`"));
    }
    // A last delay that rounding puts just past `to` still counts.
    let count = ((to - from) / step + SAME_TIME).floor() + 1.0;
    if count > MAX_DELAYS as f64 {
        return Err(bad(CMD, format!("more than {MAX_DELAYS} delays: raise `step` or narrow `from` to `to`")));
    }
    let delays: Vec<f64> = (0..count as usize).map(|k| (from + step * k as f64).min(to)).collect();
    let mut timing: Vec<Timing> = typed(p, "timing")?.unwrap_or_default();
    let delayed: String = typed(p, "delayed")?.ok_or_else(|| bad(CMD, "`delayed` must name the mover whose start is looked for"))?;
    let at = match timing.iter().position(|t| t.mover == delayed) {
        Some(at) => at,
        None => {
            timing.push(Timing { mover: delayed.clone(), ..Timing::default() });
            timing.len() - 1
        }
    };
    if timing.get(at).is_some_and(|t| t.start.is_some() || t.park_at.is_some() || t.park_after.is_some()) {
        return Err(bad(CMD, format!("`{delayed}` is the mover whose start is looked for: leave out its `start` in `timing`, and do not park it")));
    }
    let schedule = Schedule { name: None, timing };
    let call = Call::read(s, p, std::slice::from_ref(&schedule), started)?;
    let until = started + call.set.budget;
    let mut sweep = call.sweep(until);
    let mut out = FoundMotionDelay {
        result: DelayOutcome::Undecided,
        earliest: None,
        free: Vec::new(),
        tried: Vec::new(),
        not_tried: None,
        schedule: None,
        movers: call.movers.iter().map(Moves::info).collect(),
        released_joints: call.released.clone(),
        intended: Vec::new(),
        checked: String::new(),
        measurements: 0,
        elapsed_ms: 0.0,
        param_warnings: Vec::new(),
    };
    let mut after_free = false;
    for &delay in &delays {
        let now = web_time::Instant::now();
        if now >= until {
            break;
        }
        let mut timing = schedule.timing.clone();
        if let Some(timing) = timing.get_mut(at) {
            timing.start = Some(delay);
        }
        sweep.until = Some(until.min(now + call.set.budget / DELAY_SHARE));
        let name = format!("{delayed} after {} s", short(delay));
        let played = call.play(s, &mut sweep, name, call.timelines(&timing)?)?;
        out.measurements += played.measurements;
        let result = played.result;
        if let Some(reason) = result.rejected {
            return Err(bad(CMD, reason));
        }
        let free = result.result == TimingOutcome::Free;
        match out.free.last_mut() {
            Some(run) if free && after_free => run[1] = delay,
            _ if free => out.free.push([delay; 2]),
            _ => {}
        }
        after_free = free;
        let clash = result.blocked_by.as_ref();
        out.tried.push(DelayTried {
            start: delay,
            result: result.result,
            at: clash.map(|clash| clash.at),
            a: clash.and_then(|clash| clash.a.clone()),
            b: clash.and_then(|clash| clash.b.clone()),
        });
        if free && out.earliest.is_none() {
            (out.result, out.earliest, out.schedule) = (DelayOutcome::Found, Some(delay), Some(result));
            out.intended = played.intended;
        }
    }
    let left = delays.len() - out.tried.len();
    out.not_tried = (left > 0).then_some(left);
    let ended = if left > 0 { format!("The time ran out with {left} delays not tried") } else { "Every delay was tried".to_string() };
    let solved = call.movers.iter().any(Moves::solved);
    out.checked = match (out.earliest.is_some(), solved) {
        (true, _) => format!("{ended}. Only the delays tried are known: between two of them, and past them, nothing was checked."),
        (false, true) => format!(
            "{ended}, and none is known to be free. That is not a proof that there is none. Where a mover is only told by the joint solver no delay can be shown to be free: `sampled` is the best it gets."
        ),
        (false, false) => {
            format!(
                "{ended}, and none is known to be free. That is not a proof that there is none: another delay, or one between two of them, may do."
            )
        }
    };
    out.checked.push_str(&not_checked(&sweep, &out.intended));
    out.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(out)
}

/// The placements of the occurrences of `doc` in their parents.
fn own(doc: &Document) -> HashMap<u64, Mat> {
    doc.occurrences.iter().map(|o| (o.id, o.transform)).collect()
}

/// The occurrences that `doc` has elsewhere than `before`, in their parents.
fn changed(before: &HashMap<u64, Mat>, doc: &Document) -> HashMap<u64, Mat> {
    let is_changed = |o: &&solidcraft_doc::Occurrence| before.get(&o.id).is_some_and(|m| *m != o.transform);
    doc.occurrences.iter().filter(is_changed).map(|o| (o.id, o.transform)).collect()
}

fn same_place(a: &Mat, b: &Mat) -> bool {
    let (mm, turn) = transform_mismatch(a, b);
    mm <= HELD.0 && turn <= HELD.1
}

/// The value vectors of joints, as a solve is asked for them.
type Want = Vec<(u64, Vec<f64>)>;

/// Drives the joints of `t`, a copy, to `want`, those of `given` being asked for and the others
/// following. Says which one does not get there, and where it is then.
fn drive(t: &mut Session, want: &Want, given: &BTreeSet<(u64, usize)>) -> Result<Option<(NamedJoint, String)>> {
    if cancelled() {
        return Err(bad(CMD, "cancelled"));
    }
    drive_with_contact(t, want, given)?;
    for (id, index) in given {
        let Some(joint) = t.doc.assembly.joints.iter().find(|j| j.id == *id) else { continue };
        let asked = want.iter().find(|(w, _)| w == id).and_then(|(_, q)| q.get(*index)).copied();
        let got = joint.values.get(*index).copied().unwrap_or(0.0);
        let angle = joint.kind.is_angle(*index);
        if asked.is_some_and(|asked| (asked - got).abs() > if angle { HELD.1 } else { HELD.0 }) {
            let (value, unit) = if angle { (got.to_degrees(), "degrees") } else { (got, "mm") };
            let reason = format!("the joint {} does not go past {} {unit}: a limit or a closed loop holds it", joint.name, short(value));
            return Ok(Some((named(joint), reason)));
        }
    }
    Ok(None)
}

/// Why the joints could not be solved, for a schedule that is not settled then. Only a cancel ends the call.
fn not_solved(solved: Result<()>) -> Result<Option<String>> {
    match solved {
        Ok(()) => Ok(None),
        Err(_) if cancelled() => Err(bad(CMD, "cancelled")),
        Err(e) => Ok(Some(format!("the joints could not be solved from here on: {}", why(e)))),
    }
}

/// The values of joint `id` in `doc` with `x` at `index`.
fn with_value(doc: &Document, id: u64, index: usize, x: f64) -> Vec<f64> {
    let mut q = doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.values.clone()).unwrap_or_default();
    q.resize(q.len().max(index + 1), 0.0);
    if let Some(slot) = q.get_mut(index) {
        *slot = x;
    }
    q
}

/// What `driven` moves by itself, and the way it all goes for each unit of its value, where there is
/// one: along or about an axis of the joint, as the solver has it at the values `to` and between them.
/// Nothing where the time runs out before that is known: the schedules say so then.
fn carried_by(
    base: &Session,
    set: &Settings,
    joint: &Joint,
    driven: &Driven,
    to: &[f64],
    until: web_time::Instant,
) -> Result<(BTreeSet<u64>, Option<Way>)> {
    let (before, start) = (own(&base.doc), driven.start());
    let mut poses: Vec<(f64, Session)> = Vec::new();
    let mut ids: BTreeSet<u64> = BTreeSet::new();
    let mut follows = !may_leave_the_course(base, &Motion::Joint { id: joint.id });
    // A little way first: it tells what goes along where nothing else is asked for.
    let [lo, hi] = driven.travel;
    let is_away = |x: &f64| x.is_finite() && (x - start).abs() > SAME_TIME && driven.allowed(*x);
    let nudge = [start + 1.0, start - 1.0, hi, lo].into_iter().find(is_away);
    let mut last = start;
    let mut at: Vec<f64> = nudge.into_iter().collect();
    for &x in to {
        at.extend([last + (x - last) * PROBE, x]);
        last = x;
    }
    for x in at {
        if web_time::Instant::now() >= until {
            return Ok((BTreeSet::new(), None));
        }
        let mut t = base.scratch();
        let want = vec![(joint.id, with_value(&base.doc, joint.id, driven.index, driven.kept(x)))];
        match drive(&mut t, &want, &BTreeSet::from([(joint.id, driven.index)])) {
            Ok(held) => follows &= held.is_none(),
            // What it moves is not known then. The schedules say why.
            Err(e) => {
                not_solved(Err(e))?;
                return Ok((ids, None));
            }
        }
        ids.extend(changed(&before, &t.doc).into_keys());
        poses.push((x - start, t));
    }
    if ids.is_empty() {
        return Err(bad(CMD, format!("the joint {} moves nothing: its parts are held", joint.name)));
    }
    if !follows {
        return Ok((ids, None));
    }
    let mut frames = Vec::new();
    for side in [&joint.a, &joint.b] {
        frames.extend(set.doc.origin_world(&set.model, side).ok());
    }
    let axes = frames.iter().flat_map(|m| (0..3).map(|c| [3, c].map(|c| Vec3::new(m[0][c], m[1][c], m[2][c]))));
    let ways = axes.flat_map(|[on, along]| [along, -along].map(|along| [on, along])).filter_map(|[on, along]| match driven.unit {
        LegUnit::Degrees => Way::turn_by_degrees(on, along),
        LegUnit::Mm => Way::slide(along).map(|(way, _)| way),
    });
    let first: Vec<(u64, Mat)> = ids.iter().map(|&id| (id, occurrence_world(&base.doc, id))).collect();
    let fits = |way: &Way| {
        poses.iter().all(|(x, t)| {
            let Some(moved) = way.placement(*x) else { return false };
            first.iter().all(|(id, first)| same_place(&mat_mul(&moved, first), &occurrence_world(&t.doc, *id)))
        })
    };
    let way = ways.into_iter().find(fits);
    Ok((ids, way))
}

impl Call {
    fn read(s: &Session, p: &Value, schedules: &[Schedule], started: web_time::Instant) -> Result<Call> {
        let set = Settings::read(s, p)?;
        let asked: Vec<Mover> = typed(p, "movers")?.unwrap_or_default();
        if asked.is_empty() || asked.len() > MAX_MOVERS {
            return Err(bad(CMD, format!("`movers` must list 1 to {MAX_MOVERS}")));
        }
        let sample_step = seconds(p, "sample_step", false)?;
        let mut base = s.scratch();
        base.clear_pending_moves();
        base.doc_mut().assembly.contact_enabled = false;
        for j in &mut base.doc_mut().assembly.joints {
            j.suppressed |= set.release.contains(&j.id);
        }
        let mut movers: Vec<Moves> = Vec::new();
        for (k, asked) in asked.into_iter().enumerate() {
            if asked.name.is_empty() || movers.iter().any(|m| m.name == asked.name) {
                return Err(bad(CMD, format!("mover {} needs a `name` of its own", k + 1)));
            }
            let name = asked.name.clone();
            let parks = |t: &&Timing| t.mover == name;
            let parked: Vec<f64> = schedules.iter().flat_map(|k| k.timing.iter().filter(parks)).filter_map(|t| t.park_at).collect();
            movers.push(
                read_mover(s, p, &set, &base, asked, &parked, started + set.budget).map_err(|e| bad(CMD, format!("mover `{name}`: {}", why(e))))?,
            );
        }
        let mut call = Call { set, base, movers, others: Vec::new(), released: Vec::new(), sample_step };
        call.keep_apart()?;
        call.others = call.set.scene.against(s, against(p)?, &HashSet::new(), CMD)?;
        let is_moved = |o: u64| above(&call.set.doc, o).iter().any(|o| call.movers.iter().any(|m| m.ids.contains(o)));
        let joints = call.set.doc.assembly.joints.iter().filter(|j| !j.suppressed && call.set.release.contains(&j.id));
        call.released = joints.filter(|j| is_moved(j.a.occurrence) || is_moved(j.b.occurrence)).map(named).collect();
        Ok(call)
    }

    /// Refuses two movers that would have a part between them, but for joints that are solved together.
    fn keep_apart(&mut self) -> Result<()> {
        let doc = &self.set.doc;
        let meet = |a: &Moves, b: &Moves| {
            let within = |a: &BTreeSet<u64>, b: &BTreeSet<u64>| a.iter().any(|&id| above(doc, id).iter().any(|up| b.contains(up)));
            within(&a.ids, &b.ids) || within(&b.ids, &a.ids)
        };
        let mut together: Vec<usize> = Vec::new();
        for (i, a) in self.movers.iter().enumerate() {
            for (j, b) in self.movers.iter().enumerate().skip(i + 1) {
                if let Some((id, _)) = a.drives().intersection(&b.drives()).next() {
                    let joint = doc.assembly.joints.iter().find(|j| j.id == *id).map_or("", |j| &j.name);
                    return Err(bad(CMD, format!("the movers `{}` and `{}` drive the same joint, {joint}", a.name, b.name)));
                }
                if !meet(a, b) {
                    continue;
                }
                let routed = |m: &Moves| matches!(m.goes, Goes::Carried { driven: None, .. });
                if routed(a) || routed(b) {
                    return Err(bad(CMD, format!("the movers `{}` and `{}` both move the same part", a.name, b.name)));
                }
                together.extend([i, j]);
            }
            // A joint between a part on a route and one that another mover has.
            for kept in &a.kept {
                let sides = [kept.joint.a.occurrence, kept.joint.b.occurrence];
                let ties = |b: &Moves| b.name != a.name && sides.iter().any(|&o| above(doc, o).iter().any(|up| b.ids.contains(up)));
                if let Some(b) = self.movers.iter().find(|b| ties(b)) {
                    let (joint, a, b) = (&kept.named.name, &a.name, &b.name);
                    return Err(bad(CMD, format!("the joint {joint} ties the movers `{a}` and `{b}` to each other: name it in `release`")));
                }
            }
        }
        for k in together {
            if let Some(mover) = self.movers.get_mut(k)
                && let Goes::Carried { driven: Some((driven, _)), .. } = &mover.goes
            {
                mover.goes = Goes::Joint(driven.clone());
            }
        }
        Ok(())
    }

    /// When each mover moves, in the order of the movers. The inner error is what `timing` asks for that
    /// is not allowed.
    fn timelines(&self, timing: &[Timing]) -> Result<std::result::Result<Vec<Timeline>, String>> {
        for (k, t) in timing.iter().enumerate() {
            if !self.movers.iter().any(|m| m.name == t.mover) {
                return Err(bad(CMD, format!("`timing`: there is no mover `{}`", t.mover)));
            }
            if timing.iter().take(k).any(|before| before.mover == t.mover) {
                return Err(bad(CMD, format!("`timing` lists the mover `{}` twice", t.mover)));
            }
        }
        let plain = |m: &Moves| Timing { mover: m.name.clone(), ..Timing::default() };
        let timing: Vec<Timing> =
            self.movers.iter().map(|m| timing.iter().find(|t| t.mover == m.name).cloned().unwrap_or_else(|| plain(m))).collect();
        let mut out: Vec<Option<Timeline>> = vec![None; timing.len()];
        // Each round places those that wait for nobody who is not placed.
        for _ in 0..timing.len() {
            for (k, (t, mover)) in timing.iter().zip(&self.movers).enumerate() {
                if out.get(k).is_none_or(Option::is_some) {
                    continue;
                }
                let from = match &t.after {
                    None => 0.0,
                    Some(after) => {
                        let Some(at) = self.movers.iter().position(|m| m.name == *after) else {
                            return Err(bad(CMD, format!("`after`: there is no mover `{after}`")));
                        };
                        let Some(before) = out.get(at).and_then(Option::as_ref) else { continue };
                        before.done
                    }
                };
                match timeline(&self.set, mover, t, from)? {
                    Ok(placed) => {
                        if let Some(slot) = out.get_mut(k) {
                            *slot = Some(placed);
                        }
                    }
                    Err(rejected) => return Ok(Err(rejected)),
                }
            }
        }
        let placed: Option<Vec<Timeline>> = out.into_iter().collect();
        placed.map(Ok).ok_or_else(|| bad(CMD, "`after` has movers wait for each other in a circle"))
    }

    /// What a reply to `p` depends on. `None` where a body's shape has nothing to tell it by, or where the time
    /// ran out before it was known what moves.
    fn basis(&self, s: &Session, p: &Value) -> Option<String> {
        let mut h = DefaultHasher::new();
        for (key, value) in p.as_object()? {
            if key != "basis" && key != "budget_s" {
                (key, value.to_string()).hash(&mut h);
            }
        }
        // What the names in the call stand for, and the values that its studies take from the design's parameters.
        for mover in &self.movers {
            if mover.ids.is_empty() {
                return None;
            }
            mover.ids.hash(&mut h);
            match &mover.goes {
                Goes::Carried { legs, .. } => hash_legs(&mut h, legs),
                Goes::Joint(_) => {}
                Goes::Study(study) => {
                    format!("{study:?}").hash(&mut h);
                    if study.keys.iter().any(StudyKey::has_curves) {
                        format!("{:?}", self.base.doc.param_values().0).hash(&mut h);
                    }
                }
            }
            mover.drives().hash(&mut h);
        }
        hash_pairs(&mut h, &self.set.excluded);
        let mut release: Vec<&u64> = self.set.release.iter().collect();
        release.sort();
        release.hash(&mut h);
        for o in &self.set.doc.occurrences {
            o.id.hash(&mut h);
            occurrence_world(&self.set.doc, o.id).iter().flatten().for_each(|v| v.to_bits().hash(&mut h));
        }
        let checked: HashSet<&str> = self.others.iter().map(String::as_str).collect();
        let is_moved =
            |name: &str| self.set.scene.paths.get(name).is_some_and(|path| path.iter().any(|o| self.movers.iter().any(|m| m.ids.contains(o))));
        for b in &self.set.scene.world.bodies {
            if checked.contains(b.name.as_str()) || is_moved(&b.name) {
                (&b.name, b.geometry_key()?).hash(&mut h);
            }
        }
        let asm = &self.set.doc.assembly;
        for j in &asm.joints {
            format!("{:?}", (j.id, j.kind, &j.values, &j.limits, &j.exprs, j.flip, j.offset, j.offset_xy, j.angle, j.suppressed)).hash(&mut h);
            for side in [&j.a, &j.b] {
                side.occurrence.hash(&mut h);
                let frame = solidcraft_doc::joints::resolve_origin(&self.set.doc, &self.set.model, side).ok();
                frame.iter().flatten().flatten().for_each(|v| v.to_bits().hash(&mut h));
            }
        }
        let grounded: Vec<u64> = self.set.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).collect();
        format!("{:?}", (&asm.links, &asm.studies, &asm.rigid_groups, &asm.intended_contacts, &s.declared_overlaps, grounded)).hash(&mut h);
        Some(format!("{BASIS_VERSION}-{:016x}", h.finish()))
    }

    fn sweep(&self, until: web_time::Instant) -> Sweep {
        let excluded = super::Ignore { names: HashSet::new(), pairs: self.set.excluded.pairs.clone() };
        sweep_of(CMD, &self.set.scene, self.set.threshold, excluded, until)
    }

    /// What the replies rest on, in words.
    fn checked(&self, schedules: &[ScheduleResult]) -> String {
        let mut out = format!(
            "All movers of a schedule go by one clock, each at one pace within a leg. Where every mover is `followed`, the pairs were followed between the times measured too, to {} mm: a pass that goes below the clearance by less than half of that, on a stretch no longer than it, may be missing.",
            self.set.tolerance
        );
        if self.movers.iter().any(Moves::solved) {
            out.push_str(" What only the joint solver moves was measured at single times, `sample_step` apart: between them nothing is known.");
        }
        if schedules.iter().any(|k| k.result == TimingOutcome::Undecided) {
            out.push_str(" Not all of an `undecided` schedule is settled, so it is not shown to be free: see `unsettled`.");
        }
        out
    }
}

/// The mover `asked` for. `parked` are the values its joint is held at in some schedule.
fn read_mover(s: &Session, p: &Value, set: &Settings, base: &Session, asked: Mover, parked: &[f64], until: web_time::Instant) -> Result<Moves> {
    let of_joint = asked.index.is_some() || asked.values.is_some() || asked.within.is_some();
    if let Some(durations) = &asked.durations {
        durations_of(durations)?;
    }
    match (asked.occurrences, asked.joint, asked.study) {
        (Some(occurrences), None, None) if !of_joint => {
            let route =
                asked.route.is_some().then(|| p.get("movers")?.as_array()?.iter().find(|m| m["name"] == asked.name.as_str())?.get("route").cloned());
            let route = route.flatten().ok_or_else(|| bad(CMD, "`occurrences` need a `route`"))?;
            let occurrences: Vec<Value> = occurrences.into_iter().map(|o| o.0).collect();
            let check = Check::read(s, &json!({"occurrences": occurrences, "route": route, "release": p.get("release")}), "route")?;
            let mut allowed = Vec::with_capacity(check.legs.len());
            let mut values = vec![check.values_at_start(until)?];
            for leg in &check.legs {
                let on = check.carries(leg);
                let (mut limits, mut after) = (Vec::new(), Reached::new());
                for (kept, start) in check.kept.iter().zip(values.last().into_iter().flatten()) {
                    let (lets, at_end) = allows((&set.doc, &set.model), kept, &on, start.as_deref(), [0.0, leg.length], leg.unit, until)?;
                    limits.push((kept.named.clone(), lets));
                    after.push(at_end);
                }
                allowed.push(limits);
                values.push(after);
            }
            Ok(Moves {
                name: asked.name,
                occurrences: check.moved,
                ids: check.parts.iter().map(|part| part.occurrence).collect(),
                goes: Goes::Carried { parts: check.parts, legs: check.legs, driven: None },
                kept: check.kept,
                values,
                allowed,
                durations: asked.durations,
            })
        }
        (None, Some(joint), None) if asked.route.is_none() => {
            only_shown(s)?;
            let id = joint_id(s, Some(&joint.0), CMD)?;
            let joint = set.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(CMD, "no such joint"))?;
            if joint.suppressed || set.release.contains(&id) {
                return Err(bad(CMD, format!("the joint {} is suppressed or in `release`: it moves nothing", joint.name)));
            }
            if asked.values.as_ref().is_some_and(|values| values.len() > MAX_VALUES) {
                return Err(bad(CMD, format!("`values` lists at most {MAX_VALUES}")));
            }
            let driven = driven(joint, asked.index.unwrap_or(0), asked.values.as_deref().unwrap_or_default(), asked.within)?;
            let to: Vec<f64> = driven.values.iter().skip(1).chain(parked.iter().filter(|x| driven.allowed(**x))).copied().collect();
            let (ids, way) = carried_by(base, set, joint, &driven, &to, until)?;
            let top: Vec<u64> = ids.iter().copied().filter(|&id| !above(&set.doc, id).iter().any(|up| *up != id && ids.contains(up))).collect();
            let named = |id: &u64| set.doc.occurrences.iter().find(|o| o.id == *id).map(|o| MovedPart { id: o.id, name: o.name.clone() });
            let occurrences = top.iter().filter_map(named).collect();
            // A part that is in the design more than once under one id is not carried as one.
            let goes = match way.zip(carry(s, &set.doc, &top).ok()) {
                Some((way, parts)) => Goes::Carried { parts, legs: legs_of(&driven, way)?, driven: Some((driven, way)) },
                None => Goes::Joint(driven),
            };
            Ok(Moves {
                name: asked.name,
                occurrences,
                ids,
                goes,
                kept: Vec::new(),
                values: Vec::new(),
                allowed: Vec::new(),
                durations: asked.durations,
            })
        }
        (None, None, Some(study)) if asked.route.is_none() && !of_joint => {
            only_shown(s)?;
            let raw = set.doc.assembly.studies.get(study_index(s, &json!({"study": study.0}), CMD)?).ok_or_else(|| bad(CMD, "no such study"))?;
            if raw.has_model_keys() {
                return Err(bad(CMD, format!("the study {} changes parameters or configurations, not only joints", raw.name)));
            }
            let study = resolve_study(base, raw, CMD)?;
            let given = keyed(&study);
            if let Some(j) = set.doc.assembly.joints.iter().find(|j| set.release.contains(&j.id) && given.iter().any(|(id, _)| *id == j.id)) {
                return Err(bad(CMD, format!("the study {} drives the joint {}, which is in `release`", raw.name, j.name)));
            }
            let (before, mut ids, mut solved) = (own(&base.doc), BTreeSet::new(), true);
            for step in telling_steps(&study) {
                if web_time::Instant::now() >= until {
                    // As in `carried_by`.
                    (ids, solved) = (BTreeSet::new(), false);
                    break;
                }
                let mut t = base.scratch();
                let want = values_at(&t, &study, step, CMD)?;
                // Where it cannot be solved the schedules say why.
                solved &= not_solved(drive(&mut t, &want, &given).map(|_| ()))?.is_none();
                ids.extend(changed(&before, &t.doc).into_keys());
            }
            if ids.is_empty() && solved {
                return Err(bad(CMD, format!("the study {} moves nothing", raw.name)));
            }
            let goes = Goes::Study(Box::new(study));
            Ok(Moves {
                name: asked.name,
                occurrences: Vec::new(),
                ids,
                goes,
                kept: Vec::new(),
                values: Vec::new(),
                allowed: Vec::new(),
                durations: asked.durations,
            })
        }
        _ => Err(bad(CMD, "give one of `occurrences` with a `route`, `joint` with its `values`, and `study`")),
    }
}

/// The steps of `study` that tell what it moves: evenly over the whole of it, and where its keys have a point,
/// or a formula is half way between two, for what moves between two of those for a short while.
fn telling_steps(study: &MotionStudy) -> Vec<f64> {
    let last = f64::from(study.steps);
    let mut steps: Vec<f64> = (0..=APPROACH).map(|k| last * k as f64 / APPROACH as f64).collect();
    for key in &study.keys {
        steps.extend(key.points.iter().map(|(step, _)| *step));
        let curved = key.points.windows(2).enumerate().filter(|(segment, _)| key.curve(*segment).is_some());
        steps.extend(curved.filter_map(|(_, two)| Some((two.first()?.0 + two.last()?.0) / 2.0)));
    }
    steps.retain(|step| (0.0..=last).contains(step));
    steps.sort_by(f64::total_cmp);
    steps.dedup();
    steps
}

/// Joints are solved from where the design has its parts, not from where they are only shown.
fn only_shown(s: &Session) -> Result<()> {
    if s.pending_moves.is_empty() {
        return Ok(());
    }
    Err(bad(CMD, "parts are shown elsewhere than the design has them: capture their position or put them back before joints are driven"))
}

/// The seconds of legs.
fn durations_of(durations: &[f64]) -> Result<()> {
    if durations.iter().all(|d| (MIN_LEG_S..=MAX_SECONDS).contains(d)) {
        return Ok(());
    }
    Err(bad(CMD, format!("`durations` must be numbers of seconds from {MIN_LEG_S} to {MAX_SECONDS}")))
}

fn driven(joint: &Joint, index: usize, values: &[f64], within: Option<[f64; 2]>) -> Result<Driven> {
    let dofs = joint.kind.dofs().len();
    if index >= dofs {
        let has = if dofs == 0 { "does not move".to_string() } else { format!("has the values 0 to {}", dofs - 1) };
        return Err(bad(CMD, format!("the joint {} {has}", joint.name)));
    }
    let unit = if joint.kind.is_angle(index) { LegUnit::Degrees } else { LegUnit::Mm };
    let shown = |x: f64| if unit == LegUnit::Degrees { x.to_degrees() } else { x };
    let mut travel = [f64::NEG_INFINITY, f64::INFINITY];
    let limits = joint.limits.get(index).copied().flatten().map(|(a, b)| [a, b].map(shown));
    for [a, b] in limits.into_iter().chain(within) {
        if a.is_nan() || b.is_nan() {
            return Err(bad(CMD, "`within` must be two numbers"));
        }
        travel = [travel[0].max(a.min(b)), travel[1].min(a.max(b))];
    }
    let start = shown(joint.values.get(index).copied().unwrap_or(0.0));
    let driven = Driven { joint: named(joint), index, unit, values: [start].into_iter().chain(values.iter().copied()).collect(), travel };
    // Where it is only parked it does not come by the value the design has.
    if let Some(x) = driven.values.iter().find(|x| !values.is_empty() && !(x.is_finite() && driven.allowed(**x))) {
        return Err(bad(CMD, driven.outside(*x)));
    }
    Ok(driven)
}

/// The legs of `driven`, whose parts go `way` for each unit of its value.
fn legs_of(driven: &Driven, way: Way) -> Result<Vec<Planned>> {
    let at = |x: f64| way.placement(x - driven.start()).ok_or_else(|| bad(CMD, "the joint leads nowhere"));
    let leg = |two: &[f64]| match two {
        [from, to] => Ok(Planned { before: at(*from)?, way, length: to - from, unit: driven.unit, after: at(*to)? }),
        _ => Err(bad(CMD, "a leg goes from one value to another")),
    };
    driven.values.windows(2).map(leg).collect()
}

/// When `mover` moves, `from` being when the one it waits for is done. The inner error: it may not.
fn timeline(set: &Settings, mover: &Moves, t: &Timing, from: f64) -> Result<std::result::Result<Timeline, String>> {
    let wrong = |message: String| Err(bad(CMD, format!("`timing` of `{}`: {message}", mover.name)));
    let parked = match (t.park_at, t.park_after, &mover.goes) {
        (None, None, _) => None,
        (Some(x), None, _) => match mover.driven() {
            Some(driven) if x.is_finite() && driven.allowed(x) => Some(State::Parked(x)),
            Some(driven) => return Ok(Err(format!("`{}` cannot be parked there: {}", mover.name, driven.outside(x)))),
            None => return wrong("`park_at` is for a mover with a `joint`".to_string()),
        },
        (None, Some(done), Goes::Carried { legs, driven: None, .. }) if done <= legs.len() => Some(State::Rests(done)),
        (None, Some(_), Goes::Carried { legs, driven: None, .. }) => {
            return wrong(format!("`park_after` is at most {}, its number of legs", legs.len()));
        }
        _ => return wrong("`park_after` is for a mover with a `route`, and `park_at` for one with a `joint`".to_string()),
    };
    if parked.is_some() {
        if t.start.is_some() || t.after.is_some() || t.dwell.is_some() || t.durations.is_some() {
            return wrong("a parked mover does not move: leave out `start`, `after`, `dwell` and `durations`".to_string());
        }
        if let Some(State::Rests(done)) = parked {
            let held = mover.stays(set, done).into_iter().find_map(|(_, allows)| if let Allows::UpTo(_, why) = allows { Some(why) } else { None });
            if let Some(why) = held {
                return Ok(Err(format!("`{}` cannot be parked there: {why}. Name it in `release` to take it apart first.", mover.name)));
            }
        }
        return Ok(Ok(Timeline { legs: Vec::new(), parked, done: 0.0 }));
    }
    let legs = mover.legs();
    let durations = match t.durations.as_ref().or(mover.durations.as_ref()) {
        Some(durations) if durations.len() == legs => durations.clone(),
        None if legs == 0 => Vec::new(),
        Some(durations) => return wrong(format!("`durations` has {} numbers for {legs} legs", durations.len())),
        None => return wrong("it needs `durations`, the seconds each leg takes".to_string()),
    };
    durations_of(&durations)?;
    let dwell = t.dwell.clone().unwrap_or_default();
    let is_wait = |x: &f64| (0.0..=MAX_SECONDS).contains(x);
    if dwell.len() > legs || !dwell.iter().all(is_wait) || !t.start.iter().all(is_wait) {
        return wrong(format!("`start` and each `dwell`, one for a leg at most, must be from 0 to {MAX_SECONDS} seconds"));
    }
    let mut now = from + t.start.unwrap_or(0.0);
    let mut spans = Vec::with_capacity(legs);
    for (k, duration) in durations.iter().enumerate() {
        spans.push(Span { from: now, to: now + duration });
        now += duration + dwell.get(k).copied().unwrap_or(0.0);
    }
    Ok(Ok(Timeline { legs: spans, parked: None, done: now }))
}

/// What one schedule came to, and what it took.
struct Played {
    result: ScheduleResult,
    intended: Vec<DeclaredPair>,
    measurements: usize,
}

/// Up to when a schedule can be played for its joints.
struct Cut {
    clear_to: f64,
    at: f64,
    mover: Vec<String>,
    /// `None`: it is not known whether it goes on from there.
    joint: Option<NamedJoint>,
    reason: String,
}

impl Cut {
    /// The first of two.
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.clear_to.total_cmp(&other.clear_to).then(self.at.total_cmp(&other.at))
    }
}

impl Call {
    fn mover_names(&self, of: &[usize]) -> Vec<String> {
        of.iter().filter_map(|&k| self.movers.get(k)).map(|m| m.name.clone()).collect()
    }

    /// The values of the joints that are only solved, at `t`, as `doc` has the rest of them.
    fn wanted(&self, timelines: &[Timeline], t: f64, on: &Session) -> Result<Want> {
        let mut want: Want = Vec::new();
        let set = |want: &mut Want, id: u64, index: usize, x: f64| {
            if !want.iter().any(|(w, _)| *w == id) {
                want.push((id, with_value(&on.doc, id, index, x)));
            }
            if let Some(slot) = want.iter_mut().find(|(w, _)| *w == id).and_then(|(_, q)| q.get_mut(index)) {
                *slot = x;
            }
        };
        for (mover, timeline) in self.movers.iter().zip(timelines) {
            let at = timeline.at(t);
            match &mover.goes {
                Goes::Carried { .. } => {}
                Goes::Joint(driven) => set(&mut want, driven.joint.id, driven.index, driven.kept(mover.value(at).unwrap_or(0.0))),
                Goes::Study(study) => {
                    let done = match at {
                        State::On(_, part) => part,
                        State::Rests(done) => done.min(1) as f64,
                        State::Parked(_) => 0.0,
                    };
                    for (id, q) in values_at(on, study, f64::from(study.steps) * done, CMD)? {
                        for (_, index) in keyed(study).into_iter().filter(|(joint, _)| *joint == id) {
                            set(&mut want, id, index, q.get(index).copied().unwrap_or(0.0));
                        }
                    }
                }
            }
        }
        Ok(want)
    }

    /// The values that are asked for of the joints that are only solved.
    fn given(&self) -> BTreeSet<(u64, usize)> {
        self.movers.iter().filter(|m| m.solved()).flat_map(Moves::drives).collect()
    }

    /// Solves the joints over the clock, each time from the one before, `step` apart at most, and at `stop`, where
    /// a route ends before the clock does: the parts they move are looked at beside its own there.
    fn follow_joints(&self, timelines: &[Timeline], pieces: &[Piece], step: f64, stop: Option<f64>, until: web_time::Instant) -> Result<Solved> {
        let given = self.given();
        let mut out = Solved::default();
        if given.is_empty() {
            return Ok(out);
        }
        let mut times: Vec<f64> = Vec::new();
        for piece in pieces {
            let moves = self.movers.iter().zip(timelines).any(|(m, t)| m.solved() && t.leg_in(piece).is_some());
            let count = if moves { ((piece.to - piece.from) / step - SAME_TIME).ceil().max(1.0) } else { 1.0 };
            if times.len() as f64 + count > MAX_SAMPLES as f64 {
                return Err(bad(CMD, format!("the joints would be solved at more than {MAX_SAMPLES} times: raise `sample_step`")));
            }
            let count = count as usize;
            times.extend((0..=count).map(|k| if k == count { piece.to } else { piece.from + (piece.to - piece.from) * k as f64 / count as f64 }));
            times.dedup();
        }
        if let Some(stop) = stop {
            times.retain(|time| *time < stop);
            times.push(stop);
        }
        let before = own(&self.base.doc);
        let mut t = self.base.scratch();
        // To where the clock starts, in steps, so that a closed loop follows as it does afterwards.
        let start: Want = self.wanted(timelines, 0.0, &t)?;
        let joint = |id: u64| self.base.doc.assembly.joints.iter().find(|j| j.id == id);
        let from: Want = start.iter().map(|(id, _)| (*id, joint(*id).map(|j| j.values.clone()).unwrap_or_default())).collect();
        let value = |q: &[f64], i: usize| q.get(i).copied().unwrap_or(0.0);
        let far = |((_, a), (_, b)): (&(u64, Vec<f64>), &(u64, Vec<f64>))| (0..b.len()).any(|i| value(a, i) != value(b, i));
        if from.iter().zip(&start).any(far) {
            for k in 1..APPROACH {
                if web_time::Instant::now() >= until {
                    // Said below, at the first of the times.
                    break;
                }
                let part = k as f64 / APPROACH as f64;
                let between = |((id, a), (_, b)): (&(u64, Vec<f64>), &(u64, Vec<f64>))| {
                    (*id, (0..b.len()).map(|i| value(a, i) + (value(b, i) - value(a, i)) * part).collect())
                };
                let reached = drive(&mut t, &from.iter().zip(&start).map(between).collect(), &given).map(|_| ());
                if let Some(reason) = not_solved(reached)? {
                    out.ended = Some(Ended { clear_to: 0.0, at: 0.0, joint: None, reason });
                    return Ok(out);
                }
            }
        }
        let mut last: Option<(f64, Want, HashMap<u64, Mat>)> = None;
        for time in times {
            let clear_to = last.as_ref().map_or(time, |(time, ..)| *time);
            if web_time::Instant::now() >= until {
                let reason = "the time ran out before the joints were solved from here on".to_string();
                out.ended = Some(Ended { clear_to, at: time, joint: None, reason });
                break;
            }
            let want = self.wanted(timelines, time, &t)?;
            match drive(&mut t, &want, &given) {
                Ok(None) => {}
                Ok(Some((joint, reason))) => {
                    out.ended = Some(Ended { clear_to, at: time, joint: Some(joint), reason });
                    break;
                }
                Err(e) => {
                    let reason = not_solved(Err(e))?.unwrap_or_default();
                    out.ended = Some(Ended { clear_to, at: time, joint: None, reason });
                    break;
                }
            }
            let now = own(&t.doc);
            // A closed loop may close in more than one way. One that has gone over to another between two
            // times does not come back to where it was.
            if let Some((_, want, placed)) = &last {
                let mut back = t.scratch();
                let returned = drive(&mut back, want, &given).is_ok_and(|held| held.is_none()) && {
                    let came = own(&back.doc);
                    placed.iter().all(|(id, m)| came.get(id).is_some_and(|came| same_place(m, came)))
                };
                if !returned {
                    let reason = "the joint solver changes to another way of closing a loop here: a smaller `sample_step` may follow it".to_string();
                    out.ended = Some(Ended { clear_to, at: time, joint: None, reason });
                    break;
                }
            }
            let to = changed(&before, &t.doc);
            out.moved.extend(to.keys());
            let values = t.doc.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect();
            out.at.push(SolvedAt { time, to: Arc::new(to), values });
            last = Some((time, want, now));
        }
        Ok(out)
    }

    /// The bodies that move as one: those of each mover, and of each part the solver moves.
    fn sets(&self, solved: &Solved) -> Vec<Set> {
        let under = |of: &dyn Fn(&[u64]) -> bool| -> Vec<String> {
            let scene = &self.set.scene;
            scene.solid().filter(|b| scene.paths.get(&b.name).is_some_and(|path| of(path))).map(|b| b.name.clone()).collect()
        };
        let mut sets: Vec<Set> = Vec::new();
        for (k, mover) in self.movers.iter().enumerate() {
            if !mover.solved() {
                sets.push(Set { movers: vec![k], bodies: under(&|path| path.iter().any(|o| mover.ids.contains(o))), solved: false });
            }
        }
        let of_solver = |m: &Moves| m.solved();
        let mut moved = solved.moved.clone();
        moved.extend(self.movers.iter().filter(|m| of_solver(m)).flat_map(|m| m.ids.iter().copied()));
        for &id in &moved {
            // The innermost part that moves by itself has the body.
            let bodies = under(&|path| path.iter().rev().find(|o| moved.contains(o)) == Some(&id));
            let named = self.movers.iter().enumerate().filter(|(_, m)| of_solver(m) && m.ids.contains(&id)).map(|(k, _)| k);
            sets.push(Set { movers: named.collect(), bodies, solved: true });
        }
        sets.retain(|set| !set.bodies.is_empty());
        sets
    }

    /// The first time a joint does not let a mover go on along its route, and the stretches where that is not known.
    fn cut(&self, timelines: &[Timeline], duration: f64, unsettled: &mut Vec<UnsettledTime>) -> Option<Cut> {
        let mut cuts: Vec<Cut> = Vec::new();
        for (mover, timeline) in self.movers.iter().zip(timelines) {
            let Goes::Carried { legs, .. } = &mover.goes else { continue };
            if let Some(State::Rests(done)) = timeline.parked {
                for (joint, allows) in mover.stays(&self.set, done) {
                    if let Allows::Unknown(reason) = allows {
                        unsettled.push(UnsettledTime { from: 0.0, to: duration, a: None, b: None, joint: Some(joint), reason });
                    }
                }
            }
            for ((leg, span), allowed) in legs.iter().zip(&timeline.legs).zip(&mover.allowed) {
                for (joint, allowed) in allowed {
                    match allowed {
                        Allows::All => {}
                        Allows::UpTo(x, why) => {
                            let at = span.from + (span.to - span.from) * (x / leg.length);
                            let reason = format!("{why}. Name it in `release` to take it apart first.");
                            cuts.push(Cut { clear_to: at, at, mover: vec![mover.name.clone()], joint: Some(joint.clone()), reason });
                        }
                        Allows::Unknown(why) => unsettled.push(UnsettledTime {
                            from: span.from,
                            to: span.to,
                            a: None,
                            b: None,
                            joint: Some(joint.clone()),
                            reason: why.clone(),
                        }),
                    }
                }
            }
        }
        cuts.into_iter().min_by(Cut::order)
    }

    /// Where the solver did not go on, for all that it moves.
    fn cut_by_solver(&self, ended: &Ended) -> Cut {
        let of: Vec<usize> = self.movers.iter().enumerate().filter(|(_, m)| m.solved()).map(|(k, _)| k).collect();
        let (joint, reason) = (ended.joint.clone(), ended.reason.clone());
        Cut { clear_to: ended.clear_to, at: ended.at, mover: self.mover_names(&of), joint, reason }
    }

    /// The conditions a schedule rests on.
    fn conditions(&self, timelines: &[Timeline]) -> Vec<Condition> {
        let of = |(mover, timeline): (&Moves, &Timeline)| match timeline.parked? {
            State::Parked(x) => {
                let driven = mover.driven()?;
                let way = if (x - driven.start()).abs() <= SAME_TIME { "" } else { ", and the way there was not checked" };
                Some(Condition {
                    mover: mover.name.clone(),
                    joint: Some(driven.joint.clone()),
                    value: Some(x),
                    unit: Some(driven.unit),
                    reason: format!(
                        "{} is locked at {} {} all the time. The design does not lock it{way}.",
                        driven.joint.name,
                        short(x),
                        in_words(driven.unit)
                    ),
                })
            }
            State::Rests(done) => Some(Condition {
                mover: mover.name.clone(),
                joint: None,
                value: None,
                unit: None,
                reason: match done {
                    0 => format!("{} is held where the design has it all the time.", mover.name),
                    _ => format!("{} is held where leg {done} leaves it all the time. The way there was not checked.", mover.name),
                },
            }),
            State::On(..) => None,
        };
        self.movers.iter().zip(timelines).filter_map(of).collect()
    }

    /// Where everything is at `t`, the joints that are only solved being solved for it.
    fn pose(&self, timelines: &[Timeline], solved: &Solved, t: f64, until: web_time::Instant) -> Result<TimedPose> {
        let doc = &self.set.doc;
        let mut values: Vec<(u64, Vec<f64>)> = Vec::new();
        let mut parts: Vec<(u64, Mat)> = Vec::new();
        for (mover, timeline) in self.movers.iter().zip(timelines) {
            let at = timeline.at(t);
            let (Goes::Carried { parts: carried, driven, .. }, Some(moved)) = (&mover.goes, mover.moved(at)) else { continue };
            if let (Some((driven, _)), Some(x)) = (driven, mover.value(at)) {
                values.push((driven.joint.id, with_value(doc, driven.joint.id, driven.index, driven.kept(x))));
            }
            for (i, kept) in mover.kept.iter().enumerate() {
                values.extend(mover.held_at(&self.set, i, kept, at, until)?.map(|q| (kept.joint.id, q)));
            }
            parts.extend(carried.iter().map(|part| (part.occurrence, moved)));
        }
        if let Some(near) = solved.at.iter().rev().find(|at| at.time <= t + SAME_TIME).or(solved.at.first()) {
            let mut on = self.base.scratch();
            super::put(&mut on, &near.to);
            for j in &mut on.doc_mut().assembly.joints {
                if let Some((_, q)) = near.values.iter().find(|(id, _)| *id == j.id) {
                    j.values.clone_from(q);
                }
            }
            let (want, given) = (self.wanted(timelines, t, &on)?, self.given());
            if near.time != t {
                not_solved(drive(&mut on, &want, &given).map(|_| ()))?;
            }
            // As the solver has them: a joint that a motion link turns too.
            let (first, reached) = (active_joint_values(doc), active_joint_values(&on.doc));
            for (id, q) in reached {
                if first.get(&id) != Some(&q) || given.iter().any(|(given, _)| *given == id) {
                    values.push((id, q));
                }
            }
            for &id in &solved.moved {
                let back = mat_inverse(&occurrence_world(doc, id)).ok_or_else(|| bad(CMD, "where a part is cannot be told"))?;
                parts.push((id, mat_mul(&occurrence_world(&on.doc, id), &back)));
            }
        }
        let joints = values.into_iter().filter_map(|(id, q)| {
            let j = doc.assembly.joints.iter().find(|j| j.id == id)?;
            let values = q.iter().enumerate().map(|(i, x)| if j.kind.is_angle(i) { x.to_degrees() } else { *x }).collect();
            Some(JointAt { id, name: j.name.clone(), values })
        });
        let occurrences = parts.into_iter().filter(|(_, m)| !same_place(m, &IDENTITY)).filter_map(|(id, m)| {
            let o = doc.occurrences.iter().find(|o| o.id == id)?;
            Some(PartAt { id, name: o.name.clone(), moved: placement_pose(&m) })
        });
        Ok(TimedPose { at: t, joints: joints.collect(), occurrences: occurrences.collect() })
    }

    /// Plays a schedule up to where something fails.
    fn play(&self, s: &Session, sweep: &mut Sweep, name: String, timed: std::result::Result<Vec<Timeline>, String>) -> Result<Played> {
        let until = sweep.until.unwrap_or_else(web_time::Instant::now);
        let mut result = ScheduleResult {
            name,
            result: TimingOutcome::Rejected,
            rejected: None,
            duration: 0.0,
            blocked_by: None,
            intervals: Vec::new(),
            min_clearance: None,
            unsettled: Vec::new(),
            unsettled_more: None,
            unchecked: Vec::new(),
            conditions: Vec::new(),
        };
        let timelines = match timed {
            Ok(timelines) => timelines,
            Err(rejected) => {
                result.rejected = Some(rejected);
                return Ok(Played { result, intended: Vec::new(), measurements: 0 });
            }
        };
        let pieces = pieces(&timelines);
        result.duration = pieces.last().map_or(0.0, |piece| piece.to);
        result.conditions = self.conditions(&timelines);
        let step = self.sample_step.unwrap_or(result.duration / DEFAULT_SAMPLES as f64).max(MIN_LEG_S / DEFAULT_SAMPLES as f64);
        let stopped = self.cut(&timelines, result.duration, &mut result.unsettled);
        let solved = self.follow_joints(&timelines, &pieces, step, stopped.as_ref().map(|cut| cut.clear_to), until)?;
        let cut = stopped.into_iter().chain(solved.ended.as_ref().map(|ended| self.cut_by_solver(ended))).min_by(Cut::order);
        let sets = self.sets(&solved);
        let moving: HashSet<&str> = sets.iter().flat_map(|set| &set.bodies).map(String::as_str).collect();
        let still: Vec<String> = self.others.iter().filter(|name| !moving.contains(name.as_str())).cloned().collect();
        let end = cut.as_ref().map_or(result.duration, |cut| cut.clear_to);
        let (mut measurements, mut intended, mut at_least) = (0, Vec::new(), f64::INFINITY);
        let mut before = TimingOutcome::Free;
        for (k, &piece) in pieces.iter().enumerate() {
            let on: Vec<Option<(usize, Span)>> = timelines.iter().map(|t| t.leg_in(&piece)).collect();
            let legs = self.movers.iter().zip(&on).filter_map(|(m, on)| Some(MovingLeg { mover: m.name.clone(), leg: on.as_ref()?.0 + 1 }));
            let mut row = Interval {
                from: piece.from,
                to: piece.to,
                moving: legs.collect(),
                result: TimingOutcome::NotPlayed,
                sample_step: None,
                min_clearance: None,
            };
            let never = cut.as_ref().is_some_and(|cut| cut.at <= piece.from);
            let past = never || piece.from > end || (piece.from == end && piece.to > piece.from);
            if result.blocked_by.is_some() || past {
                // The joint that ends the clock does so in this piece.
                if result.blocked_by.is_none() && cut.as_ref().is_some_and(|cut| cut.clear_to >= piece.from && cut.clear_to < piece.to) {
                    row.result = if cut.as_ref().is_some_and(|cut| cut.joint.is_some()) { TimingOutcome::Blocked } else { TimingOutcome::Undecided };
                }
                result.intervals.push(row);
                continue;
            }
            let part = Piece { from: piece.from, to: piece.to.min(end) };
            let found = self.play_piece(s, sweep, &timelines, &solved, &sets, &still, (piece, part), k == 0, until)?;
            measurements += found.measurements;
            for pair in found.intended {
                if !intended.iter().any(|known: &DeclaredPair| (&known.a, &known.b) == (&pair.a, &pair.b)) {
                    intended.push(pair);
                }
            }
            result.unsettled.extend(found.unsettled);
            for pair in found.unchecked {
                if !result.unchecked.iter().any(|known| (&known.a, &known.b) == (&pair.a, &pair.b)) {
                    result.unchecked.push(pair);
                }
            }
            row.sample_step = found.sample_step;
            let open = result.unsettled.iter().any(|u| u.from < part.to && u.to > part.from || (u.from == part.from && part.to == part.from));
            row.result = match found.first {
                Some((first, movers)) => {
                    let closer = runs_into(&first.a, &first.b, self.set.threshold);
                    let when = if first.at == 0.0 { "from the start".to_string() } else { format!("after {} s", short(first.clear_to)) };
                    result.blocked_by = Some(Clash {
                        at: first.at,
                        clear_to: first.clear_to,
                        movers,
                        joint: None,
                        exact: Some(first.exact),
                        reason: format!("{closer} {when}"),
                        pose: self.pose(&timelines, &solved, first.at, until)?,
                        a: Some(first.a),
                        b: Some(first.b),
                    });
                    TimingOutcome::Blocked
                }
                None if cut.as_ref().is_some_and(|cut| cut.joint.is_some() && cut.clear_to < piece.to) => TimingOutcome::Blocked,
                None if open || part.to < piece.to => TimingOutcome::Undecided,
                // Nothing moves: it is as it was when the piece before ended.
                None if k > 0 && row.moving.is_empty() && before == TimingOutcome::Undecided => TimingOutcome::Undecided,
                None if found.sampled => TimingOutcome::Sampled,
                None => TimingOutcome::Free,
            };
            before = row.result;
            if row.result != TimingOutcome::Blocked {
                row.min_clearance = found.nearest.as_ref().map(|n| n.distance);
                at_least = at_least.min(found.at_least);
                result.min_clearance = match (result.min_clearance.take(), found.nearest) {
                    (Some(least), Some(here)) if here.distance >= least.distance => Some(least),
                    (least, here) => here.or(least),
                };
            }
            result.intervals.push(row);
        }
        // Of every pair of those intervals, also of one that no gap could be measured of.
        result.min_clearance = result.min_clearance.map(|least| NearestInTime { at_least: at_least.min(least.distance), ..least });
        if let (None, Some(cut)) = (&result.blocked_by, cut) {
            match cut.joint {
                Some(joint) => {
                    result.blocked_by = Some(Clash {
                        at: cut.at,
                        clear_to: cut.clear_to,
                        a: None,
                        b: None,
                        movers: cut.mover,
                        joint: Some(joint),
                        exact: None,
                        reason: cut.reason,
                        pose: self.pose(&timelines, &solved, cut.clear_to, until)?,
                    });
                }
                None => result.unsettled.push(UnsettledTime {
                    from: cut.clear_to,
                    to: result.duration,
                    a: None,
                    b: None,
                    joint: None,
                    reason: cut.reason,
                }),
            }
        }
        // Only what comes before something fails matters.
        if let Some(clash) = &result.blocked_by {
            let at = clash.at;
            result.unsettled.retain(|u| u.from < at);
            result.unsettled.iter_mut().for_each(|u| u.to = u.to.min(at));
        }
        result.unsettled.sort_by(|p, q| p.from.total_cmp(&q.from).then_with(|| (&p.a, &p.b).cmp(&(&q.a, &q.b))));
        result.result = if result.blocked_by.is_some() {
            TimingOutcome::Blocked
        } else if !result.unsettled.is_empty() {
            TimingOutcome::Undecided
        } else if result.intervals.iter().any(|row| row.result == TimingOutcome::Sampled) {
            TimingOutcome::Sampled
        } else {
            TimingOutcome::Free
        };
        let more = result.unsettled.len().saturating_sub(MAX_UNSETTLED);
        result.unsettled.truncate(MAX_UNSETTLED);
        result.unsettled_more = (more > 0).then_some(more);
        Ok(Played { result, intended, measurements })
    }

    /// Plays one piece of the clock up to `part`'s end, each set of bodies against those after it and what
    /// stands still.
    #[allow(clippy::too_many_arguments)]
    fn play_piece(
        &self,
        s: &Session,
        sweep: &mut Sweep,
        timelines: &[Timeline],
        solved: &Solved,
        sets: &[Set],
        still: &[String],
        (piece, part): (Piece, Piece),
        first_piece: bool,
        until: web_time::Instant,
    ) -> Result<Found> {
        let mut out = Found { at_least: f64::INFINITY, ..Found::default() };
        let seconds = piece.to - piece.from;
        // The sweep goes by how far the fastest mover comes, in mm or degrees, so that what is known to the
        // tolerance is known to it in the design and not in seconds.
        let pace = |mover: &Moves, timeline: &Timeline| match (&mover.goes, timeline.leg_in(&piece)) {
            (Goes::Carried { legs, .. }, Some((k, span))) => legs.get(k).map(|leg| leg.length / (span.to - span.from)),
            _ => None,
        };
        let paces: Vec<Option<f64>> = self.movers.iter().zip(timelines).map(|(m, t)| pace(m, t)).collect();
        let solver_moves = self.movers.iter().zip(timelines).any(|(m, t)| m.solved() && t.leg_in(&piece).is_some());
        let fastest = paces.iter().flatten().map(|pace| pace.abs() * seconds).fold(0.0, f64::max);
        let length = if fastest > 0.0 { fastest } else { seconds };
        let time = |x: f64| if length > 0.0 { piece.from + seconds * (x / length) } else { piece.from };
        let place = |t: f64| if seconds > 0.0 { length * ((t - piece.from) / seconds) } else { 0.0 };
        let anything = solver_moves || fastest > 0.0;
        let mut end = if anything { place(part.to) } else { 0.0 };

        let samples: Vec<&SolvedAt> = solved.at.iter().filter(|at| at.time >= piece.from && at.time <= part.to).collect();
        // What only the solver moves is not told to be free, also with nothing beside it.
        if solver_moves {
            let apart = samples.windows(2).filter_map(|two| Some(two.last()?.time - two.first()?.time));
            (out.sampled, out.sample_step) = (true, Some(apart.fold(0.0, f64::max)));
        }
        let is_moving = |set: &Set| if set.solved { solver_moves } else { set.movers.iter().any(|&k| paces.get(k).is_some_and(Option::is_some)) };
        for (i, set) in sets.iter().enumerate() {
            let moves = is_moving(set);
            // What rests was checked against what rests when the last of the two came to rest.
            let mut against: Vec<String> = if moves || first_piece { still.to_vec() } else { Vec::new() };
            for other in sets.iter().skip(i + 1).filter(|other| moves || first_piece || is_moving(other)) {
                against.extend(other.bodies.iter().cloned());
            }
            if against.is_empty() {
                continue;
            }
            let open = |from: f64, to: f64, reason: String| UnsettledTime { from: time(from), to: time(to), a: None, b: None, joint: None, reason };
            if web_time::Instant::now() >= until {
                out.unsettled.push(open(0.0, end, "the time ran out before this was looked at".to_string()));
                out.at_least = 0.0;
                break;
            }
            let mut together = Together::default();
            for ((mover, timeline), pace) in self.movers.iter().zip(timelines).zip(&paces) {
                let Goes::Carried { parts, legs, .. } = &mover.goes else { continue };
                let before = mover.moved(timeline.at(piece.from)).ok_or_else(|| bad(CMD, "a mover leads nowhere"))?;
                let way = timeline.leg_in(&piece).and_then(|(k, _)| legs.get(k)).zip(*pace);
                let way = way.map_or(Way::STILL, |(leg, pace)| leg.way.scaled(pace * seconds / length));
                together.legs.push(Leg { parts: parts.clone(), before, way });
            }
            together.solved = samples.iter().map(|at| (place(at.time), at.to.clone())).collect();
            if solver_moves {
                together.unfollowed = sets.iter().filter(|set| set.solved).flat_map(|set| set.bodies.iter().cloned()).collect();
            }
            // A rest is one position.
            let mut positions = if anything { vec![0.0, end] } else { vec![0.0] };
            if solver_moves {
                positions.extend(together.solved.iter().map(|(x, _)| *x).filter(|x| *x > 0.0 && *x < end));
                positions.sort_by(f64::total_cmp);
                positions.dedup();
            }
            sweep.moving.clone_from(&set.bodies);
            sweep.candidates = against;
            sweep.step = end;
            sweep.positions = positions;
            let unfollowed = together.unfollowed.clone();
            sweep.motion = Motion::Leg(together);
            sweep.until = Some(until);
            let followed = tried(s, sweep, self.set.tolerance).and_then(|tried| Followed::of(tried, 0.0, self.set.threshold));
            let followed = match followed {
                Ok(followed) => followed,
                Err(_) if cancelled() => return Err(bad(CMD, "cancelled")),
                Err(e) => {
                    out.unsettled.push(open(0.0, end, format!("this could not be worked out: {}", why(e))));
                    out.at_least = 0.0;
                    continue;
                }
            };
            out.measurements += followed.measurements;
            out.intended.extend(followed.intended);
            if followed.too_many {
                out.unsettled.push(open(0.0, end, TOO_MANY_UNKNOWN.to_string()));
            }
            for stretch in followed.open {
                let solver = unfollowed.contains(&stretch.a) || unfollowed.contains(&stretch.b);
                // Not known between the samples: that is what `sampled` says.
                if solver && stretch.between {
                    continue;
                }
                // Its uncertainty is put down to the solver first, though here it is what was measured.
                let reason = if solver { "what was measured does not tell whether the pair is too close" } else { stretch.reason };
                let row = open(stretch.from, stretch.to, reason.to_string());
                out.unsettled.push(UnsettledTime { a: Some(stretch.a), b: Some(stretch.b), ..row });
            }
            out.unchecked.extend(followed.unchecked);
            out.at_least = out.at_least.min(followed.at_least);
            if let Some(near) = followed.nearest {
                let here = NearestInTime {
                    distance: near.distance,
                    at_least: followed.at_least,
                    a: near.a,
                    b: near.b,
                    at: time(near.at),
                    from: near.from,
                    to: near.to,
                    exact: near.exact,
                };
                out.nearest = match out.nearest.take() {
                    Some(least) if least.distance <= here.distance => Some(least),
                    _ => Some(here),
                };
            }
            if let Some(first) = followed.first {
                // The sets after this one matter up to there. What the solver moves is where it is known to be only at
                // its samples, so they are looked at up to the one that comes then.
                let known = samples.iter().map(|at| place(at.time)).find(|x| *x >= first.at);
                end = known.filter(|_| solver_moves).unwrap_or(first.at);
                if out.first.as_ref().is_some_and(|(before, _)| before.at <= time(first.at)) {
                    continue;
                }
                let other = sets.iter().find(|other| other.bodies.contains(&first.b));
                let mut of = set.movers.clone();
                of.extend(other.iter().flat_map(|other| &other.movers).filter(|k| !set.movers.contains(k)));
                let first = First { clear_to: time(first.clear_to), at: time(first.at), ..first };
                out.first = Some((first, self.mover_names(&of)));
                if end <= 0.0 {
                    break;
                }
            }
        }
        // A pair that could not be measured where its boxes show it clear all the same is no matter.
        let is_open = |a: &str, b: &str| out.unsettled.iter().any(|u| u.a.as_deref() == Some(a) && u.b.as_deref() == Some(b));
        let unchecked = std::mem::take(&mut out.unchecked);
        out.unchecked = unchecked.into_iter().filter(|pair| is_open(&pair.a, &pair.b)).collect();
        Ok(out)
    }
}

/// What one piece of the clock came to.
#[derive(Default)]
struct Found {
    /// The pair that fails first, at times of the clock, and the movers it is of.
    first: Option<(First, Vec<String>)>,
    unsettled: Vec<UnsettledTime>,
    unchecked: Vec<crate::schema::sweep_clearance::UncheckedPair>,
    nearest: Option<NearestInTime>,
    /// No pair comes nearer than this, also none that has no gap measured. 0: not known.
    at_least: f64,
    sampled: bool,
    sample_step: Option<f64>,
    intended: Vec<DeclaredPair>,
    measurements: usize,
}
