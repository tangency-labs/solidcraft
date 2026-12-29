//! `inspect.find_removal_path` (#44138): a bounded search for a route that takes parts out.
//!
//! It is apart from the check of a route that is given ([`super`]), and rests on it: a route is put
//! together from the legs the caller names, breadth first, so the one with the fewest legs comes first,
//! and each leg is played as a leg of a given route is. Only a leg that is free is gone on from. The
//! search ends without a route when nothing is left to try or its time is up; neither says that there
//! is no route, so the answer is then `undecided`.

use std::collections::{HashSet, VecDeque};

use serde_json::Value;
use solidcraft_doc::{IDENTITY, Mat, apply_point};
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::watch::cancelled;

use super::super::super::CommandSpec;
use super::{Check, Nearest, bad, play_leg, why, wrong_waypoint};
use crate::params::direction3;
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
             → result: found | undecided (none was found within these bounds: there may be one all the same); occurrences: [{id, name}]; route: [waypoints] (for inspect.removal_path; none with fewer legs was found free) or null; min_clearance (over the route) or null; legs_checked; legs_blocked; legs_unsettled; checked (how the search ended); kept_joints?; released_joints?; measurements; elapsed_ms. \
             On a copy: neither the design nor its undo steps change",
        );

/// One leg takes this part of the search's time at most.
const LEG_SHARE: u32 = 10;
/// Most places the parts are gone on from.
const MAX_PLACES: usize = 10_000;
/// Two places nearer than this, in mm and in the entries of a turn, are one.
const SAME_PLACE: f64 = 1e-6;

/// A place the parts come to, by legs that are all free.
struct Reached {
    moved: Mat,
    /// The legs to it, by their places in the list of choices.
    by: Vec<usize>,
    least: Option<Nearest>,
}

fn find_removal_path(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    let reply = search(s, p, started).map_err(|e| bad(CMD, why(e)))?;
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// Whether the parts are out: all the corners of the boxes around them past `line` along `out`.
struct Goal {
    corners: Vec<Vec3>,
    out: Vec3,
    line: f64,
}

impl Goal {
    fn of(check: &Check, out: Vec3) -> Result<Goal> {
        let corners = |names: &[String]| -> Result<Vec<Vec3>> {
            let names: HashSet<&str> = names.iter().map(String::as_str).collect();
            let mut corners = Vec::with_capacity(8 * names.len());
            for b in check.scene.world.bodies.iter().filter(|b| names.contains(b.name.as_str())) {
                let bounds = if b.body.is_mesh() { Ok(b.mesh_bounds()) } else { b.body.exact_bounds() };
                let bounds = bounds.map_err(|e| bad(CMD, format!("how far {} reaches cannot be told: {e}", b.name)))?;
                let (lo, hi) = (bounds.min, bounds.max);
                for x in [lo.x, hi.x] {
                    for y in [lo.y, hi.y] {
                        corners.extend([lo.z, hi.z].map(|z| Vec3::new(x, y, z)));
                    }
                }
            }
            Ok(corners)
        };
        let line = corners(&check.candidates)?.into_iter().map(|c| c.dot(out)).fold(f64::NEG_INFINITY, f64::max);
        Ok(Goal { corners: corners(&check.moving)?, out, line: line + check.threshold })
    }

    fn met(&self, moved: &Mat) -> bool {
        self.corners.iter().all(|c| apply_point(moved, *c).dot(self.out) >= self.line)
    }
}

/// `moved`, by which two places are told apart.
fn place(moved: &Mat) -> Vec<i64> {
    moved.iter().flat_map(|row| row.iter().take(3)).map(|v| (v / SAME_PLACE).round() as i64).collect()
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
    let out = p.get("out").and_then(direction3).and_then(|out| out.normalized());
    let out = out.ok_or_else(|| bad(CMD, "`out` must be a direction [x, y, z] that is not zero"))?;
    let mut check = Check::read(s, p, "legs")?;
    check.reverse = false;
    let goal = Goal::of(&check, out)?;
    let until = started + check.budget;
    let mut sweep = check.sweep(until);

    let given = p.get("legs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let (mut checked, mut blocked, mut unsettled, mut measurements) = (0, 0, 0, 0);
    let mut reached: HashSet<Vec<i64>> = [place(&IDENTITY)].into();
    let mut found = goal.met(&IDENTITY).then(|| Reached { moved: IDENTITY, by: Vec::new(), least: None });
    let mut from: VecDeque<Reached> = [Reached { moved: IDENTITY, by: Vec::new(), least: None }].into();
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
            let to = place(&leg.after);
            if reached.contains(&to) {
                continue;
            }
            let leg_until = until.min(now + check.budget / LEG_SHARE);
            sweep.until = Some(leg_until);
            checked += 1;
            let played = match play_leg(s, &mut sweep, &check, &leg, at.by.len() + 1, leg_until) {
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
            let next = Reached { moved: leg.after, by: at.by.iter().copied().chain([k]).collect(), least };
            reached.insert(to);
            if goal.met(&next.moved) {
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
        Some(_) => "Every leg of the route was checked as inspect.removal_path checks it.".to_string(),
        None => {
            let open =
                if unsettled > 0 { format!(" {unsettled} legs were not settled, and no route was looked for over them.") } else { String::new() };
            format!(
                "{ended}, and none was found that takes the parts out. That is not a proof that there is none: other or shorter legs, or more of them, may do it.{open}"
            )
        }
    };
    let route = found.as_ref().map(|route| route.by.iter().filter_map(|&k| given.get(k).cloned()).collect());
    Ok(FoundRemovalPath {
        result: if found.is_some() { SearchOutcome::Found } else { SearchOutcome::Undecided },
        occurrences: check.moved.clone(),
        route,
        min_clearance: found.and_then(|route| route.least),
        legs_checked: checked,
        legs_blocked: blocked,
        legs_unsettled: unsettled,
        checked: checked_text,
        kept_joints: check.kept.iter().map(|kept| kept.named.clone()).collect(),
        released_joints: check.released.clone(),
        measurements,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        param_warnings: Vec::new(),
    })
}
