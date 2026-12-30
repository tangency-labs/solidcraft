//! `inspect.find_removal_path` (#44138): a bounded search for a route that takes parts out.
//!
//! It is apart from the check of a route that is given ([`super`]), and rests on it: a route is put
//! together from the legs the caller names, breadth first, so the one with the fewest legs comes first,
//! and each leg is played as a leg of a given route is. Only a leg that is free is gone on from. The
//! search ends without a route when nothing is left to try or its time is up; neither says that there
//! is no route, so the answer is then `undecided`.

use std::collections::{HashSet, VecDeque};
use std::f64::consts::FRAC_PI_2;
use std::sync::Arc;

use cad_geom::way_out::WayOut;
use serde_json::Value;
use solidcraft_doc::{IDENTITY, Mat};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::watch::cancelled;

use super::super::super::CommandSpec;
use super::{Check, Nearest, Reached, bad, not_checked, play_leg, why, wrong_waypoint};
use crate::params::direction3;
use crate::schema::motion_analysis::DeclaredPair;
use crate::schema::removal_path::{Choices, DEFAULT_LEGS, FindRemovalPathParams, FoundRemovalPath, MAX_LEGS, SearchOutcome};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "inspect.find_removal_path";
const CONTRACT: TypedContract<FindRemovalPathParams> = TypedContract::new();

pub(super) const COMMAND: CommandSpec =
    CommandSpec::new(CMD, "Find Removal Path", crate::checked!("inspect.find_removal_path", find_removal_path))
        .icon("interference")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<FoundRemovalPath>)
        .params(
            "occurrences: [id|name] (the parts that move, held together as one; a grounded one is refused); legs: [waypoints as the route of inspect.removal_path takes them] (1 to 24: a route is put together from these, each as often as it is needed); \
             out: [x,y,z] (the direction the parts are to come out in, world: they are out where they are all past everything they are checked against); max_legs?: 1 to 10 (default 4); against?, exclude_pairs?, release?, clearance?, gap_tolerance?: as inspect.removal_path; budget_s?: seconds (default 60, 10 in a browser; at most 3600; one leg takes a tenth of it at most) \
             → result: found | undecided (none was found within these bounds: there may be one all the same); occurrences: [{id, name}]; route: [waypoints] (for inspect.removal_path; none with fewer legs was found free) or null; min_clearance (over the route) or null; legs_checked; legs_blocked; legs_unsettled; checked (how the search ended); kept_joints?; released_joints?; intended? (pairs declared intended that the route was not checked for); measurements; elapsed_ms. \
             On a copy: neither the design nor its undo steps change",
        );

/// One leg takes this part of the search's time at most.
const LEG_SHARE: u32 = 10;
/// Most places the parts are gone on from.
const MAX_PLACES: usize = 10_000;
/// Two places nearer than this, in mm and in the entries of a turn, are one.
const SAME_PLACE: f64 = 1e-6;

/// Where within a quarter turn one is told from the next: no angle that a route is likely to stop at.
const BETWEEN_QUARTERS: f64 = 0.38;

/// A place the parts come to, by legs that are all free.
struct Place {
    moved: Mat,
    /// The values of the kept joints there.
    values: Reached,
    /// The legs to it, by their places in the list of choices.
    by: Vec<usize>,
    least: Option<Nearest>,
    /// No pair comes nearer than this on those legs, also none that has no gap measured.
    at_least: f64,
    /// The pairs declared intended that those legs were not checked for.
    intended: Arc<Vec<DeclaredPair>>,
}

fn find_removal_path(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    // Off a copy, as `inspect.removal_path` does.
    let reply = search(&s.scratch(), p, started).map_err(|e| bad(CMD, why(e)))?;
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// The boxes around the bodies `names`, where the design has them.
fn boxes(check: &Check, names: &[String]) -> Result<Vec<Aabb3>> {
    let names: HashSet<&str> = names.iter().map(String::as_str).collect();
    let bodies = check.scene.world.bodies.iter().filter(|b| names.contains(b.name.as_str()));
    let bounds = |b: &solidcraft_doc::ModelBody| if b.body.is_mesh() { Ok(b.mesh_bounds()) } else { b.body.exact_bounds() };
    bodies.map(|b| bounds(b).map_err(|e| bad(CMD, format!("how far {} reaches cannot be told: {e}", b.name)))).collect()
}

/// Whether how far a kept joint has turned matters to where the parts may go on to.
fn turns_matter(check: &Check) -> bool {
    check.kept.iter().any(|kept| limited_angles(kept).next().is_some())
}

/// Which values of the joint are angles with limits.
fn limited_angles(kept: &super::Kept) -> impl Iterator<Item = usize> + '_ {
    kept.joint.limits.iter().enumerate().filter(|(i, limit)| limit.is_some() && kept.joint.kind.is_angle(*i)).map(|(i, _)| i)
}

/// `moved`, by which two places are told apart, and with it how far the joints with limits have turned: the
/// parts may come to one place with a joint a full turn on, and go on from there another way.
fn place(moved: &Mat, check: &Check, values: &Reached) -> Vec<i64> {
    let mut out: Vec<i64> = moved.iter().flat_map(|row| row.iter().take(3)).map(|v| (v / SAME_PLACE).round() as i64).collect();
    for (kept, values) in check.kept.iter().zip(values) {
        let quarter = |i: usize| values.as_ref()?.get(i).map(|angle| (angle / FRAC_PI_2 + BETWEEN_QUARTERS).floor() as i64);
        out.extend(limited_angles(kept).map(|i| quarter(i).unwrap_or(i64::MIN)));
    }
    out
}

/// `known` and those of `more` that are not among them.
fn with_new(known: &Arc<Vec<DeclaredPair>>, more: Vec<DeclaredPair>) -> Arc<Vec<DeclaredPair>> {
    let told: HashSet<(&str, &str)> = known.iter().map(|pair| (pair.a.as_str(), pair.b.as_str())).collect();
    let new: Vec<DeclaredPair> = more.into_iter().filter(|pair| !told.contains(&(pair.a.as_str(), pair.b.as_str()))).collect();
    if new.is_empty() { known.clone() } else { Arc::new(known.iter().cloned().chain(new).collect()) }
}

fn search(s: &Session, p: &Value, started: web_time::Instant) -> Result<FoundRemovalPath> {
    let legs = p.get("legs").cloned().unwrap_or(Value::Null);
    let Choices(_) = serde_json::from_value(legs).map_err(|e| bad(CMD, format!("`legs`: {e}")))?;
    let max_legs = match p.get("max_legs") {
        None | Some(Value::Null) => DEFAULT_LEGS,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_LEGS).contains(n))
            .ok_or_else(|| bad(CMD, format!("`max_legs` must be a whole number from 1 to {MAX_LEGS}")))?,
    };
    let no_direction = || bad(CMD, "`out` must be a direction [x, y, z] that is not zero");
    let out = p.get("out").and_then(direction3).ok_or_else(no_direction)?;
    let mut check = Check::read(s, p, "legs")?;
    check.reverse = false;
    let carried = boxes(&check, &check.moving)?;
    let goal = WayOut::past(&boxes(&check, &check.candidates)?, out, check.threshold).ok_or_else(no_direction)?;
    let until = started + check.budget;
    let mut sweep = check.sweep(until);

    let given = p.get("legs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let (mut checked, mut blocked, mut unsettled, mut measurements) = (0, 0, 0, 0);
    let turns = turns_matter(&check);
    let values = check.values_at_start(until)?;
    let mut reached: HashSet<Vec<i64>> = [place(&IDENTITY, &check, &values)].into();
    let start = Place { moved: IDENTITY, values, by: Vec::new(), least: None, at_least: f64::INFINITY, intended: Arc::default() };
    let mut from: VecDeque<Place> = VecDeque::new();
    let mut found = None;
    if goal.holds(&carried, &IDENTITY) {
        found = Some(start);
    } else {
        from.push_back(start);
    }
    let mut ended = format!("Every route of up to {max_legs} of these legs was tried");
    'search: while found.is_none() {
        let Some(at) = from.pop_front() else { break };
        for (k, choice) in check.waypoints.iter().enumerate() {
            let now = web_time::Instant::now();
            if now >= until {
                ended = "The time ran out".to_string();
                break 'search;
            }
            let leg = choice.leg(at.moved, &wrong_waypoint(k))?;
            let leg_until = until.min(now + check.budget / LEG_SHARE);
            let values = if turns { check.values_after(&leg, &at.values, leg_until)? } else { Reached::new() };
            let to = place(&leg.after, &check, &values);
            if reached.contains(&to) {
                continue;
            }
            sweep.until = Some(leg_until);
            checked += 1;
            let played = match play_leg(s, &mut sweep, &check, &leg, at.by.len() + 1, &at.values, leg_until) {
                Ok(played) => played,
                Err(e) if cancelled() => return Err(e),
                Err(_) => {
                    unsettled += 1;
                    continue;
                }
            };
            measurements += played.measurements;
            if played.blocked.is_some() {
                blocked += 1;
                continue;
            }
            if !played.unsettled.is_empty() {
                unsettled += 1;
                continue;
            }
            let least = match (at.least.clone(), played.nearest) {
                (Some(least), Some(here)) => Some(least.and(here)),
                (least, here) => least.or(here),
            };
            let by = at.by.iter().copied().chain([k]).collect();
            let at_least = at.at_least.min(played.at_least);
            let next = Place { moved: leg.after, values: played.values, by, least, at_least, intended: with_new(&at.intended, played.intended) };
            reached.insert(to);
            if goal.holds(&carried, &next.moved) {
                found = Some(next);
                break 'search;
            }
            if next.by.len() < max_legs {
                if reached.len() > MAX_PLACES {
                    ended = format!("The parts were taken to {MAX_PLACES} places, and no further");
                    break 'search;
                }
                from.push_back(next);
            }
        }
    }
    let checked_text = match &found {
        Some(route) if route.by.is_empty() => "The parts are out as the design has them.".to_string(),
        Some(route) => {
            format!("Every leg of the route was checked as inspect.removal_path checks it.{}", not_checked(&sweep, &route.intended))
        }
        None => {
            let open =
                if unsettled > 0 { format!(" {unsettled} legs were not settled, and no route was looked for over them.") } else { String::new() };
            format!(
                "{ended}, and none was found that takes the parts out. That is not a proof that there is none: other or shorter legs, or more of them, may do it.{open}{}",
                not_checked(&sweep, &[])
            )
        }
    };
    let intended = found.as_ref().map(|route| route.intended.to_vec()).unwrap_or_default();
    let route = found.as_ref().map(|route| route.by.iter().filter_map(|&k| given.get(k).cloned()).collect());
    Ok(FoundRemovalPath {
        result: if found.is_some() { SearchOutcome::Found } else { SearchOutcome::Undecided },
        occurrences: check.moved.clone(),
        route,
        min_clearance: found.and_then(|route| Some(route.least?.with_all(route.at_least))),
        legs_checked: checked,
        legs_blocked: blocked,
        legs_unsettled: unsettled,
        checked: checked_text,
        kept_joints: check.kept.iter().map(|kept| kept.named.clone()).collect(),
        released_joints: check.released.clone(),
        intended,
        measurements,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        param_warnings: Vec::new(),
    })
}
