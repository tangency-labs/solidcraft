//! `inspect.installation_steps` (#44141): for a sequence of assembly or removal steps, the first
//! one that leaves a part with nothing that holds it, and the first one where a part or the
//! gripper that carries it doesn't get through. It changes nothing.
//!
//! What holds a part is read from the exact flat faces that lie on each other and balanced
//! against the weights as `assembly.stability` does for a whole assembly, per rigid group and
//! without friction. The ways in and out are checked on the exact volumes they sweep. What can't
//! be told from those is said to be undecided, never to hold; what the call leaves out is listed
//! as not checked. A step that can't be worked out doesn't end the others: only cancelling does.

mod reach;
mod sequence;
mod site;
mod standing;

use serde_json::Value;

use self::sequence::{Sequence, State};
use self::site::Site;
use self::standing::{Group, Picture};
use super::CommandSpec;
use crate::params::bad;
use crate::schema::installation_steps::{
    BlockedHow, GroupStanding, GroupState, HeldPart, InstallationCheck, InstallationPart, InstallationStepsParams, PartRole, PreviousChecks,
    StepAction, StepCheck, StepContact, StepStatus, WithSupport,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.installation_steps";
const CONTRACT: TypedContract<InstallationStepsParams> = TypedContract::new();

const MAX_STEPS: usize = 64;
const MAX_BODIES: usize = 256;
const MAX_SUPPORTS: usize = 16;
const MAX_JAWS: usize = 16;
const MAX_MOVES: usize = 16;
const MAX_GIVEN: usize = 64;
const MAX_POINTS: usize = 64;
const MAX_NAME: usize = 200;
/// The longest move and the farthest coordinate (mm).
const MAX_MOVE: f64 = 1e6;

const SCOPE: &str = "Checked at rest and one step at a time: weight along -Z against contacts that only push, without friction, on rigid parts. \
    Fixtures, temporary supports and what a hand or a gripper holds count as firm. \
    A margin above 0 says the parts stand where they are, not what they, a joint, a clamp or a gripper can bear, nor that they stay when \
    pushed, tilted or moved. A gripper is checked for room, not for its force. Turns on the way are not checked.";

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Installation Steps", crate::checked!("inspect.installation_steps", run))
    .icon("interference")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<InstallationCheck>)
    .params(
        "steps: [{action: install|remove|hold|release|fasten|unfasten|place_support|remove_support, parts?: [id|name|[occurrence ids, outermost first]], \
         supports?: [name], moves?: [[dx,dy,dz]…] (straight moves, world mm: install from where the parts are fetched to their place in the design, remove from there out), \
         keep_hold?: bool (install: held until a release step), grip?: {jaws: [{name?, min, max (a box, world mm) | part (a part of the design), open?: [dx,dy,dz]}] \
         (where they hold the parts at their place in the design), on?: [parts the jaws may touch], approach?: [[dx,dy,dz]…], withdraw?: [[dx,dy,dz]…]}, name?}]; \
         supports?: [{name, part?}] (temporary supports the steps place and take away); fixed?: [part] (fixtures besides the grounded parts no step moves or holds and the design's own bodies); \
         contacts?: [{part, on?: part|support name (default: the ground), points: [[x,y,z]…]}] (contact points that push straight up, in place of the ones read off the faces); \
         tolerance?: mm (default 0.01); previous?: [basis…] (of an earlier reply) \
         → status: blocked|unsupported|unresolved|ok, first_unsupported, first_blocked, first_unresolved (step index or null, whatever the end state), parts: [{part, path, at_start: \
         fixture|installed|waiting|support|gripper}], start: [group] (what does not stand before the first step), steps: [{step, action, status, reasons, parts, installed, held: [{part, by: hand|gripper}], supports, \
         contacts_gained, contacts_lost: [{part, on, kind: flat|given|other|hold, min?, max?}], groups: [{parts, state: stands|falls|free|unresolved, margin_mm, mass_kg, center_of_mass_mm, rests_on, carries?, lost?, \
         not_fastened_to?, with_support?: [{support, state, margin_mm}], why?}] (those that don't stand and those that changed), path: [{phase: approach|grip|carry|release|withdraw, translate, requested_mm, \
         stopped_by: [{moving, gripper, body, how: overlaps|touches}]}], unchecked: [{a, b, phase?, why}], not_checked: [text], basis}], previous?: {still_valid, invalidated: [index]}, scope. \
         Parts installed in different steps are one rigid piece only from a fasten step on. Another grip or order gives the steps it affects another basis (reads only: nothing changes)",
    )];

/// Whether the caller has cancelled.
fn cancelled() -> bool {
    solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled())
}

/// An error when the caller has cancelled: the one thing that ends the whole check.
fn stop_if_cancelled() -> Result<()> {
    if cancelled() { Err(EngineError::Cancelled(CMD.into())) } else { Ok(()) }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: InstallationStepsParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let tolerance = params.tolerance.unwrap_or(0.01);
    if !(tolerance > 0.0 && tolerance <= 1.0) {
        return Err(bad(CMD, "`tolerance` must be above 0 and at most 1 mm"));
    }
    if params.previous.as_ref().is_some_and(|p| p.len() > MAX_STEPS) {
        return Err(bad(CMD, format!("`previous` can list at most {MAX_STEPS} steps")));
    }
    let mut site = Site::of(s, tolerance)?;
    let plan = Sequence::read(s, &site, &params)?;
    // Every step has to fit the one before it, whatever comes out of the checks.
    let mut states = vec![plan.start(&site)];
    for i in 0..plan.steps.len() {
        if let Some(last) = states.last() {
            states.push(plan.after(&site, last, i)?);
        }
    }
    let first = states.first().cloned().unwrap_or_else(|| plan.start(&site));
    let mut last = standing::picture(&mut site, &plan, &first)?;
    let start: Vec<GroupStanding> = last.groups.iter().filter(|g| g.row.state != GroupState::Stands).map(|g| g.row.clone()).collect();
    if !start.is_empty() {
        site.warnings.push("not everything stands before the first step (`start`): list what is held there by something else in `fixed`".into());
    }
    let mut steps: Vec<StepCheck> = Vec::new();
    let mut found: Vec<Found> = Vec::new();
    for (i, pair) in states.windows(2).enumerate() {
        let [before, after] = pair else { continue };
        let now = standing::picture(&mut site, &plan, after)?;
        let (step, says) = check(&mut site, &plan, &params, i, (before, &last), (after, &now))?;
        steps.push(step);
        found.push(says);
        last = now;
    }
    let previous = params.previous.as_ref().map(|earlier| {
        let mut checks = PreviousChecks::default();
        for (i, basis) in earlier.iter().enumerate() {
            let holds = basis.is_some() && steps.iter().any(|x| x.basis == *basis);
            if holds { checks.still_valid.push(i) } else { checks.invalidated.push(i) }
        }
        checks
    });
    let reply = InstallationCheck {
        status: steps.iter().map(|x| x.status).min().unwrap_or(StepStatus::Ok),
        first_unsupported: found.iter().position(|f| f.unsupported),
        first_blocked: found.iter().position(|f| f.blocked),
        first_unresolved: found.iter().position(|f| f.unresolved),
        parts: site
            .atoms
            .iter()
            .zip(&plan.roles)
            .filter(|(a, _)| !a.bodies.is_empty())
            .map(|(a, role)| InstallationPart { part: a.label.clone(), path: a.path.clone(), at_start: *role })
            .collect(),
        start,
        previous,
        steps,
        scope: SCOPE.into(),
        warnings: std::mem::take(&mut site.warnings),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// What a step's check comes to. Its status names only the worst of it.
struct Found {
    blocked: bool,
    unsupported: bool,
    unresolved: bool,
}

/// One step: the ways it takes, the contacts it makes and ends, and how everything is held after.
fn check(
    site: &mut Site,
    plan: &Sequence,
    params: &InstallationStepsParams,
    i: usize,
    (before, was): (&State, &Picture),
    (after, now): (&State, &Picture),
) -> Result<(StepCheck, Found)> {
    let Some(step) = plan.steps.get(i) else { return Err(EngineError::Other(format!("{CMD}: step {i} is missing"))) };
    let ways = reach::reach(site, plan, before, after, i)?;
    let touched: Vec<usize> = if step.parts.is_empty() {
        step.supports.iter().filter_map(|x| plan.supports.get(*x)).flat_map(|x| x.parts.iter().copied()).collect()
    } else {
        step.parts.clone()
    };
    let (mut had, mut has) = match step.action {
        // Nothing comes or goes.
        StepAction::Fasten | StepAction::Unfasten => (Vec::new(), Vec::new()),
        _ => (contacts(site, plan, before, step, &touched)?, contacts(site, plan, after, step, &touched)?),
    };
    for g in before.grips() {
        had.extend(reach::holds(site, plan, before, g)?);
    }
    for g in after.grips() {
        has.extend(reach::holds(site, plan, after, g)?);
    }
    if step.action == StepAction::Install && !step.keep_hold {
        // Held on the way in, let go in place.
        had.extend(if step.grip.is_some() { ways.grip.clone() } else { hand(site, &step.parts) });
    }
    let gained: Vec<StepContact> = has.iter().filter(|c| !had.contains(c)).cloned().collect();
    let lost: Vec<StepContact> = had.into_iter().filter(|c| !has.contains(c)).collect();
    let groups = changed(site, plan, after, was, now, &lost)?;

    let mut reasons: Vec<String> = Vec::new();
    for stop in ways.path.iter().flat_map(|p| &p.stopped_by) {
        let what = if stop.gripper { "the gripper's " } else { "" };
        let how = match stop.how {
            BlockedHow::Overlaps => "runs into",
            BlockedHow::Touches => "touches",
        };
        let said = format!("{what}{} {how} {}", stop.moving, stop.body);
        if !reasons.contains(&said) {
            reasons.push(said);
        }
    }
    for g in &groups {
        let names = g.parts.join(", ");
        match g.state {
            GroupState::Stands => {}
            GroupState::Falls => reasons.push(match g.margin_mm {
                Some(margin) if margin < 0.0 => format!("nothing holds {names}: its centre of mass is {:.3} mm outside its contacts", -margin),
                _ => format!("nothing holds {names}"),
            }),
            GroupState::Free => reasons.push(format!("{names} touches nothing that is held up")),
            GroupState::Unresolved => reasons.push(format!("{names} is undecided: {}", g.why.join("; "))),
        }
    }
    if !ways.misses.is_empty() {
        reasons.push(match ways.grip.is_empty() {
            true => "the gripper touches none of the parts it is to hold".into(),
            false => format!("the gripper does not touch {}", ways.misses.iter().map(|p| site.label(*p)).collect::<Vec<_>>().join(", ")),
        });
    }
    if !ways.unchecked.is_empty() {
        reasons.push(format!("{} on the way could not be checked", pairs(ways.unchecked.len())));
    }
    let stands = |test: &dyn Fn(GroupState) -> bool| groups.iter().any(|g| test(g.state));
    let found = Found {
        blocked: ways.path.iter().any(|p| !p.stopped_by.is_empty()),
        unsupported: stands(&|s| matches!(s, GroupState::Falls | GroupState::Free)),
        unresolved: !ways.misses.is_empty() || !ways.unchecked.is_empty() || stands(&|s| s == GroupState::Unresolved),
    };
    let tried: Vec<&str> = groups.iter().flat_map(|g| &g.with_support).map(|w| w.support.as_str()).collect();
    let out = StepCheck {
        step: i,
        name: step.name.clone(),
        action: step.action,
        status: match found {
            Found { blocked: true, .. } => StepStatus::Blocked,
            Found { unsupported: true, .. } => StepStatus::Unsupported,
            Found { unresolved: true, .. } => StepStatus::Unresolved,
            _ => StepStatus::Ok,
        },
        reasons,
        parts: step.parts.iter().map(|p| site.label(*p)).collect(),
        installed: (0..after.here.len())
            .filter(|p| {
                after.here.get(*p) == Some(&true) && after.held.get(*p).is_some_and(Option::is_none) && plan.roles.get(*p) != Some(&PartRole::Fixture)
            })
            .map(|p| site.label(p))
            .collect(),
        held: after.held.iter().enumerate().filter_map(|(p, hold)| Some(HeldPart { part: site.label(p), by: (*hold)?.by })).collect(),
        supports: plan.supports.iter().zip(&after.props).filter(|(_, there)| **there).map(|(x, _)| x.name.clone()).collect(),
        contacts_gained: gained,
        contacts_lost: lost,
        path: ways.path,
        unchecked: ways.unchecked,
        not_checked: ways.not_checked,
        basis: plan.basis(site, before, after, i, params, &tried),
        groups,
    };
    Ok((out, found))
}

fn pairs(n: usize) -> String {
    if n == 1 { "1 pair".into() } else { format!("{n} pairs") }
}

fn hand(site: &Site, parts: &[usize]) -> Vec<StepContact> {
    use crate::schema::installation_steps::ContactKind;
    let row = |p: &usize| StepContact { part: site.label(*p), on: "hand".into(), kind: ContactKind::Hold, min: None, max: None };
    parts.iter().map(row).collect()
}

/// The contacts of what the step touches: of its parts, and of the supports it places.
fn contacts(site: &mut Site, plan: &Sequence, state: &State, step: &sequence::Step, touched: &[usize]) -> Result<Vec<StepContact>> {
    let mut all = standing::contacts_of(site, plan, state, touched)?;
    let names: Vec<&str> = step.supports.iter().filter_map(|x| Some(plan.supports.get(*x)?.name.as_str())).collect();
    // A support without a body has only the contacts given by hand.
    for c in standing::given_rows(site, plan, state) {
        if names.contains(&c.on.as_str()) && !all.contains(&c) {
            all.push(c);
        }
    }
    Ok(all)
}

/// The groups to report: those that don't stand, and those that changed since the step before.
fn changed(site: &mut Site, plan: &Sequence, after: &State, was: &Picture, now: &Picture, lost: &[StepContact]) -> Result<Vec<GroupStanding>> {
    let mut out = Vec::new();
    for Group { parts, row } in &now.groups {
        let old = was.groups.iter().find(|g| g.parts == *parts).map(|g| &g.row);
        if row.state == GroupState::Stands && old == Some(row) {
            continue;
        }
        let mut row = row.clone();
        for c in lost {
            let other = if row.parts.contains(&c.part) {
                &c.on
            } else if row.parts.contains(&c.on) {
                &c.part
            } else {
                continue;
            };
            if !row.lost.contains(other) {
                row.lost.push(other.clone());
            }
        }
        if row.state != GroupState::Stands {
            let there = |p: usize| after.here.get(p) == Some(&true) && !parts.contains(&p);
            let ties = site
                .rigid
                .iter()
                .copied()
                .chain(site.moving.iter().enumerate().filter(|(j, _)| !after.joints.contains(j)).map(|(_, (a, b, _))| (*a, *b)));
            for (a, b) in ties {
                let other = match (parts.contains(&a), parts.contains(&b)) {
                    (true, false) => b,
                    (false, true) => a,
                    _ => continue,
                };
                let name = site.label(other);
                if there(other) && !row.not_fastened_to.contains(&name) {
                    row.not_fastened_to.push(name);
                }
            }
            // Asked only where it first comes up: it is the same answer until something changes.
            if old.is_none_or(|old| old.state == GroupState::Stands || old.state != row.state) {
                row.with_support = with_supports(site, plan, after, parts)?;
            }
        }
        out.push(row);
    }
    Ok(out)
}

/// How a group would be held with each temporary support that is not in place.
fn with_supports(site: &mut Site, plan: &Sequence, state: &State, parts: &[usize]) -> Result<Vec<WithSupport>> {
    let mut out = Vec::new();
    for (x, support) in plan.supports.iter().enumerate().filter(|(x, _)| state.props.get(*x) == Some(&false)) {
        let mut with = state.clone();
        if let Some(there) = with.props.get_mut(x) {
            *there = true;
        }
        let picture = standing::picture(site, plan, &with)?;
        if let Some(g) = picture.groups.iter().find(|g| g.parts == *parts) {
            out.push(WithSupport { support: support.name.clone(), state: g.row.state, margin_mm: g.row.margin_mm });
        }
    }
    Ok(out)
}
