//! Test straight insertions into the evaluated assembly without moving the design.
//! All successful approaches end at the same pose. The set already fitted therefore
//! determines the remaining problem, independent of how each part got there.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_doc::ModelBody;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::record::Vec3;

use super::{CommandSpec, Scene, Seat, box_gap, slide, slide_reach, world_box};
use crate::params::bad;
use crate::schema::insertion::{Attempt, InsertionParams, Part, Plan, Status};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

pub(super) const CMD: &str = "inspect.insertion";
const CONTRACT: TypedContract<InsertionParams> = TypedContract::new();

pub(crate) static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Insertion", crate::checked!("inspect.insertion", run))
    .icon("interference")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Plan>)
    .params("parts: [{path: [occurrence IDs from root to part], moves: [[dx,dy,dz], ...] (1 to 8 alternative translations in world mm from staging to the current pose), locked?: bool (no other step may cross this one)}] in preferred order, 1 to 8 parts. All other bodies are fixed. max_checks?: 1 to 128 slides (default 32), tolerance?: first-contact precision in mm (0 to 1, excluding 0, default 0.01). Returns status, steps (zero-based indices into attempts for a complete order), attempts with distances and blocking pairs, fixed bodies, unsupported bodies and scope. Geometry only, no joint or tool checks. Does not move the design.")];

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let InsertionParams { parts, max_checks, tolerance } = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let limit = max_checks.unwrap_or(32);
    let tolerance = tolerance.unwrap_or(0.01);
    if !(1..=8).contains(&parts.len()) || !(1..=128).contains(&limit) || !(tolerance > 0.0 && tolerance <= 1.0) {
        return Err(bad(CMD, "need 1 to 8 parts, 1 to 128 checks and a tolerance above 0 and at most 1 mm"));
    }
    if s.model.results.iter().any(|r| r.error.is_some()) {
        return Err(bad(CMD, "resolve failed features before checking insertion"));
    }
    if !s.doc.placements_complete() {
        return Err(bad(CMD, "cannot check insertion with an incomplete assembly placement list"));
    }
    let scene = Scene::of(s, CMD)?;
    if scene.world.bodies.len() > 256 {
        return Err(bad(CMD, "at most 256 bodies for an insertion search"));
    }
    let mut groups = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if part.path.is_empty() || part.path.len() > 64 || !(1..=8).contains(&part.moves.len()) {
            return Err(bad(CMD, "give each part a path of 1 to 64 occurrence IDs and 1 to 8 moves"));
        }
        if s.occurrence_placement(&part.path)?.grounded {
            return Err(bad(CMD, "leave grounded parts out of the list: they are already installed"));
        }
        if parts.iter().take(i).any(|p| p.path.starts_with(&part.path) || part.path.starts_with(&p.path)) {
            return Err(bad(CMD, "each part must be a separate placement, not another step's parent or child"));
        }
        for m in &part.moves {
            if solidcraft_doc::unit_direction(m.0).is_none() || m.0.len() >= 1e9 {
                return Err(bad(CMD, "give a nonzero translation shorter than 1e9 mm"));
            }
        }
        let group: Vec<_> = scene.world.bodies.iter().filter(|b| scene.paths.get(&b.name).is_some_and(|p| p.starts_with(&part.path))).collect();
        if group.is_empty() {
            return Err(bad(CMD, format!("no bodies at occurrence path {:?}", part.path)));
        }
        groups.push(group);
    }
    let mut fixed = Vec::new();
    let mut unsupported = BTreeSet::new();
    for b in &scene.world.bodies {
        let path = scene.paths.get(&b.name).ok_or_else(|| bad(CMD, format!("missing placement for {}", b.name)))?;
        if !parts.iter().any(|p| path.starts_with(&p.path)) {
            fixed.push(b);
        }
        if b.body.is_mesh() || !b.is_closed() || b.body.exact_bounds().is_err() {
            unsupported.insert(b.name.as_str());
        }
    }
    let mut plan = Plan {
        status: Status::Incomplete,
        steps: Vec::new(),
        attempts: Vec::new(),
        fixed: fixed.iter().map(|b| b.name.clone()).collect(),
        unsupported: Vec::new(),
        scope: "Straight rigid moves only, with all other evaluated bodies fixed. No joint, tool, support, thread, deformation or variation checks."
            .into(),
    };
    let mut search = Search { parts: &parts, groups, fixed, unsupported: &unsupported, tolerance, limit, visited: BTreeSet::new(), plan: &mut plan };
    let status = search.find(&mut Vec::new())?;
    plan.status = status;
    let reached: BTreeSet<_> = plan.attempts.iter().flat_map(|a| &a.unchecked).flat_map(|(a, b)| [a.as_str(), b.as_str()]).collect();
    plan.unsupported = unsupported.intersection(&reached).map(|name| (*name).to_owned()).collect();
    serde_json::to_value(plan).map_err(|e| bad(CMD, e.to_string()))
}

struct Search<'a> {
    parts: &'a [Part],
    groups: Vec<Vec<&'a ModelBody>>,
    fixed: Vec<&'a ModelBody>,
    unsupported: &'a BTreeSet<&'a str>,
    tolerance: f64,
    limit: usize,
    visited: BTreeSet<Vec<usize>>,
    plan: &'a mut Plan,
}

impl Search<'_> {
    // At most eight levels. Only recurse after a checked slide, so a successful
    // branch is itself a forward replay from the fixed set to the finished assembly.
    fn find(&mut self, installed: &mut Vec<usize>) -> Result<Status> {
        if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
            return Err(bad(CMD, "cancelled"));
        }
        if installed.len() == self.parts.len() {
            return Ok(Status::Found);
        }
        let mut key = installed.clone();
        key.sort_unstable();
        if !self.visited.insert(key) {
            return Ok(Status::NoOrderFound);
        }
        let mut others = self.fixed.clone();
        for &i in installed.iter() {
            if let Some(group) = self.groups.get(i) {
                others.extend_from_slice(group);
            }
        }
        for (i, part) in self.parts.iter().enumerate() {
            if installed.contains(&i) {
                continue;
            }
            // No later part can pass a locked step, nor can that step pass an earlier one.
            if part.locked && i != installed.len() {
                break;
            }
            let group = self.groups.get(i).ok_or_else(|| bad(CMD, "missing part"))?;
            for m in &part.moves {
                if self.plan.attempts.len() >= self.limit {
                    return Ok(Status::BudgetExhausted);
                }
                let result = trial(group, &others, m.0, self.tolerance, self.unsupported);
                // A failed measurement rules out this attempt only. Cancellation
                // applies to the whole search, even on the last attempted slide.
                if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
                    return Err(bad(CMD, "cancelled"));
                }
                let (seat, unchecked_reason) = match result {
                    Ok(seat) if seat.unchecked.is_empty() => (seat, None),
                    Ok(seat) => (seat, Some("A pair along this move could not be checked as closed solids.".to_owned())),
                    Err(e) => (Seat::default(), Some(e.to_string())),
                };
                let clear = seat.stopped_by.is_none() && seat.overlapping_at_start.is_empty() && unchecked_reason.is_none();
                let index = self.plan.attempts.len();
                self.plan.attempts.push(Attempt {
                    installed: installed.clone(),
                    path: part.path.clone(),
                    translate: [m.0.x, m.0.y, m.0.z],
                    requested_mm: m.0.len(),
                    travel_mm: if unchecked_reason.is_none() && seat.overlapping_at_start.is_empty() { seat.travel } else { 0.0 },
                    stopped_by: seat.stopped_by,
                    overlapping_at_start: seat.overlapping_at_start,
                    touching_at_start: seat.touching_at_start,
                    unchecked: seat.unchecked,
                    unchecked_reason,
                });
                if clear {
                    installed.push(i);
                    self.plan.steps.push(index);
                    let status = self.find(installed)?;
                    if matches!(status, Status::Found) {
                        return Ok(status);
                    }
                    installed.pop();
                    self.plan.steps.pop();
                    if matches!(status, Status::BudgetExhausted) {
                        return Ok(status);
                    }
                    // Trying another direction for this part leaves the same obstacles.
                    break;
                }
            }
            if part.locked {
                break;
            }
        }
        if self.plan.attempts.iter().any(|a| a.unchecked_reason.is_some()) {
            return Ok(Status::Incomplete);
        }
        Ok(Status::NoOrderFound)
    }
}

fn trial(group: &[&ModelBody], others: &[&ModelBody], by: Vec3, tolerance: f64, unsupported: &BTreeSet<&str>) -> Result<Seat> {
    let direction = solidcraft_doc::unit_direction(by).ok_or_else(|| bad(CMD, "zero move"))?;
    let travel = by.len();
    let back = by * -1.0;
    let reaches: Vec<_> = group.iter().map(|b| slide_reach(b, back, 0.0)).collect();
    let mut seat = Seat { travel, ..Seat::default() };
    // A mesh or sheet matters only if one of the swept boxes reaches it.
    // Check this before staging, since the moving part itself can contain a mesh.
    if !unsupported.is_empty() {
        for (body, reach) in group.iter().zip(&reaches) {
            for other in others {
                if (unsupported.contains(body.name.as_str()) || unsupported.contains(other.name.as_str())) && box_gap(reach, &world_box(other)) <= 0.0
                {
                    seat.unchecked.push((body.name.clone(), other.name.clone()));
                }
            }
        }
        if !seat.unchecked.is_empty() {
            return Ok(seat);
        }
    }
    let mut staged = Vec::new();
    let mut solid_reaches = Vec::new();
    for (&body, reach) in group.iter().zip(reaches) {
        if unsupported.contains(body.name.as_str()) {
            continue;
        }
        if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
            return Err(bad(CMD, "cancelled"));
        }
        let moved = solidcraft_kernel::transform(&body.body, back, Vec3::ZERO, Vec3::Z, 0.0)
            .map_err(|e| bad(CMD, format!("could not stage {}: {e}", body.name)))?;
        solid_reaches.push(reach);
        staged.push(ModelBody::new(body.name.clone(), moved, body.feature));
    }
    let moving: Vec<_> = staged.iter().collect();
    slide(&moving, others, &solid_reaches, direction, 0.0, tolerance, CMD, seat)
}
