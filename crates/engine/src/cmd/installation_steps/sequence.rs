//! The steps read from the call, and what is where between them.

use sha2::{Digest, Sha256};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::site::{Site, pieces};
use super::{CMD, MAX_JAWS, MAX_MOVE, MAX_MOVES, MAX_NAME, MAX_STEPS, MAX_SUPPORTS};
use crate::params::bad;
use crate::schema::installation_steps::{Grip, HeldBy, InstallationStep, InstallationStepsParams, PartAt, PartRole, StepAction};
use crate::{Result, Session};

/// A piece of a gripper, where it is when it holds the parts in place.
pub(super) struct JawBody {
    pub name: String,
    pub body: Body,
    pub bounds: Aabb3,
    pub inexact: Option<&'static str>,
    /// How it moves to let go.
    pub open: Option<Vec3>,
}

pub(super) struct Gripper {
    pub jaws: Vec<JawBody>,
    /// The parts of the design it is made of.
    tools: Vec<usize>,
    /// The parts it may touch.
    pub on: Vec<usize>,
    pub approach: Option<Vec<Vec3>>,
    pub withdraw: Option<Vec<Vec3>>,
}

pub(super) struct Step {
    pub action: StepAction,
    pub name: Option<String>,
    /// The parts it is done to, as listed: each its own and everything inside it.
    pub sets: Vec<Vec<usize>>,
    /// All of them.
    pub parts: Vec<usize>,
    pub supports: Vec<usize>,
    pub moves: Option<Vec<Vec3>>,
    pub keep_hold: bool,
    pub grip: Option<Gripper>,
    /// The step as given, for its [`basis`].
    given: InstallationStep,
}

pub(super) struct Support {
    pub name: String,
    /// The parts of the design it is made of.
    pub parts: Vec<usize>,
}

/// What holds a part up in a contact given by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum On {
    Ground,
    Part(usize),
    Support(usize),
}

pub(super) struct Given {
    pub part: Vec<usize>,
    pub on: Vec<On>,
    pub points: Vec<[f64; 3]>,
}

/// The whole call, read.
pub(super) struct Sequence {
    pub steps: Vec<Step>,
    pub supports: Vec<Support>,
    pub given: Vec<Given>,
    pub roles: Vec<PartRole>,
}

/// What holds a part from one step to another.
#[derive(Clone, Copy)]
pub(super) struct Hold {
    pub by: HeldBy,
    /// The step that took hold of it.
    pub step: usize,
}

/// What is where between two steps.
#[derive(Clone)]
pub(super) struct State {
    /// The parts in place, temporary supports not among them.
    pub here: Vec<bool>,
    pub held: Vec<Option<Hold>>,
    /// The temporary supports in place.
    pub props: Vec<bool>,
    /// Pairs of parts that are one rigid piece.
    pub ties: Vec<(usize, usize)>,
    /// The joints that move, by their index in [`Site::moving`], that were there from the start.
    pub joints: Vec<usize>,
}

impl State {
    /// The steps whose gripper still holds something, in their order.
    pub fn grips(&self) -> Vec<usize> {
        let mut all: Vec<usize> = self.held.iter().flatten().filter(|h| h.by == HeldBy::Gripper).map(|h| h.step).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Whether the gripper of step `g` holds `part`.
    pub fn grips_part(&self, g: usize, part: usize) -> bool {
        self.held.get(part).copied().flatten().is_some_and(|h| h.by == HeldBy::Gripper && h.step == g)
    }
}

impl Sequence {
    pub fn read(s: &Session, site: &Site, p: &InstallationStepsParams) -> Result<Sequence> {
        if p.steps.is_empty() || p.steps.len() > MAX_STEPS {
            return Err(bad(CMD, format!("`steps` must hold 1 to {MAX_STEPS} steps")));
        }
        let listed = p.supports.as_deref().unwrap_or_default();
        if listed.len() > MAX_SUPPORTS {
            return Err(bad(CMD, format!("`supports` can list at most {MAX_SUPPORTS} supports")));
        }
        let mut roles: Vec<PartRole> = site.atoms.iter().map(|a| if a.path.is_empty() { PartRole::Fixture } else { PartRole::Installed }).collect();
        let mut supports: Vec<Support> = Vec::new();
        for (i, support) in listed.iter().enumerate() {
            let name = named(&support.name, &format!("supports[{i}].name"))?;
            if supports.iter().any(|x| x.name == name) {
                return Err(bad(CMD, format!("two supports are called `{name}`")));
            }
            let parts = match &support.part {
                Some(at) => site.resolve(s, at, &format!("supports[{i}].part"))?,
                None => Vec::new(),
            };
            claim(site, &mut roles, &parts, PartRole::Support)?;
            supports.push(Support { name, parts });
        }
        let mut steps = Vec::with_capacity(p.steps.len());
        for (i, step) in p.steps.iter().enumerate() {
            steps.push(read_step(s, site, &supports, &mut roles, step, i)?);
        }
        for (i, at) in p.fixed.iter().flatten().enumerate() {
            let parts = site.resolve(s, at, &format!("fixed[{i}]"))?;
            claim(site, &mut roles, &parts, PartRole::Fixture)?;
        }
        // A part some step moves, holds or lets go of is not a fixture, grounded in the design or
        // not. One that others are only fastened to can be.
        let only_joined = |step: &&Step| matches!(step.action, StepAction::Fasten | StepAction::Unfasten);
        for (i, (atom, role)) in site.atoms.iter().zip(&mut roles).enumerate() {
            let named = || steps.iter().filter(|step| step.parts.contains(&i));
            let Some(first) = named().find(|step| !only_joined(step)) else {
                if atom.grounded && *role == PartRole::Installed {
                    *role = PartRole::Fixture;
                }
                if matches!(role, PartRole::Support | PartRole::Gripper) && named().next().is_some() {
                    return Err(bad(CMD, format!("{} can't be a step's part and a support or a gripper", atom.label)));
                }
                continue;
            };
            if *role != PartRole::Installed {
                return Err(bad(CMD, format!("{} can't be a step's part and a fixture, a support or a gripper", atom.label)));
            }
            if first.action == StepAction::Install {
                *role = PartRole::Waiting;
            }
        }
        let given = read_contacts(s, site, &supports, p)?;
        Ok(Sequence { steps, supports, given, roles })
    }

    /// What is where before the first step.
    pub fn start(&self, site: &Site) -> State {
        let here: Vec<bool> = self.roles.iter().map(|r| matches!(r, PartRole::Fixture | PartRole::Installed)).collect();
        let there = |i: usize| here.get(i) == Some(&true);
        State {
            held: vec![None; here.len()],
            props: vec![false; self.supports.len()],
            ties: site.rigid.iter().filter(|(a, b)| there(*a) && there(*b)).copied().collect(),
            joints: site.moving.iter().enumerate().filter(|(_, (a, b, _))| there(*a) && there(*b)).map(|(i, _)| i).collect(),
            here,
        }
    }

    /// What is where after step `i` is done to `state`.
    pub fn after(&self, site: &Site, state: &State, i: usize) -> Result<State> {
        let mut next = state.clone();
        let Some(step) = self.steps.get(i) else { return Ok(next) };
        let wrong = |part: Option<&usize>, why: &str| {
            let name = part.map(|p| site.label(*p)).unwrap_or_default();
            Err(bad(CMD, format!("steps[{i}]: {name} {why}")))
        };
        let missing = step.parts.iter().find(|p| state.here.get(**p) != Some(&true));
        let set_held = |next: &mut State, by: Option<Hold>| {
            for p in &step.parts {
                if let Some(held) = next.held.get_mut(*p) {
                    *held = by;
                }
            }
        };
        let by = Hold { by: if step.grip.is_some() { HeldBy::Gripper } else { HeldBy::Hand }, step: i };
        let moved = |p: usize| step.parts.contains(&p);
        match step.action {
            StepAction::Install => {
                if let Some(p) = step.parts.iter().find(|p| state.here.get(**p) != Some(&false)) {
                    return wrong(Some(p), "is in place already");
                }
                for p in &step.parts {
                    if let Some(here) = next.here.get_mut(*p) {
                        *here = true;
                    }
                }
                next.ties.extend(site.rigid.iter().filter(|(a, b)| moved(*a) && moved(*b)));
                if step.keep_hold {
                    set_held(&mut next, Some(by));
                }
            }
            StepAction::Remove => {
                if missing.is_some() {
                    return wrong(missing, "is not in place");
                }
                for p in &step.parts {
                    if let Some(here) = next.here.get_mut(*p) {
                        *here = false;
                    }
                }
                set_held(&mut next, None);
                next.ties.retain(|(a, b)| !moved(*a) && !moved(*b));
                next.joints.retain(|j| site.moving.get(*j).is_some_and(|(a, b, _)| !moved(*a) && !moved(*b)));
            }
            StepAction::Hold => {
                if missing.is_some() {
                    return wrong(missing, "is not in place");
                }
                if let Some(p) = step.parts.iter().find(|p| state.held.get(**p).is_some_and(Option::is_some)) {
                    return wrong(Some(p), "is held already");
                }
                set_held(&mut next, Some(by));
            }
            StepAction::Release => {
                if let Some(p) = step.parts.iter().find(|p| state.held.get(**p).is_none_or(Option::is_none)) {
                    return wrong(Some(p), "is not held");
                }
                set_held(&mut next, None);
            }
            StepAction::Fasten => {
                if missing.is_some() {
                    return wrong(missing, "is not in place");
                }
                let first = step.parts.first().copied().unwrap_or(0);
                next.ties.extend(step.parts.iter().skip(1).map(|p| (first, *p)));
            }
            StepAction::Unfasten => {
                if missing.is_some() {
                    return wrong(missing, "is not in place");
                }
                for set in &step.sets {
                    let cut = |a: usize, b: usize| set.contains(&a) != set.contains(&b);
                    next.ties.retain(|(a, b)| !cut(*a, *b));
                    next.joints.retain(|j| site.moving.get(*j).is_some_and(|(a, b, _)| !cut(*a, *b)));
                }
            }
            StepAction::PlaceSupport | StepAction::RemoveSupport => {
                let place = step.action == StepAction::PlaceSupport;
                for x in &step.supports {
                    let Some(there) = next.props.get_mut(*x) else { continue };
                    if *there == place {
                        let name = self.supports.get(*x).map(|x| x.name.as_str()).unwrap_or_default();
                        let why = if place { "is in place already" } else { "is not in place" };
                        return Err(bad(CMD, format!("steps[{i}]: the support `{name}` {why}")));
                    }
                    *there = place;
                }
            }
        }
        Ok(next)
    }

    /// The gripper of step `g`, if it has one.
    pub fn gripper(&self, g: usize) -> Option<&Gripper> {
        self.steps.get(g)?.grip.as_ref()
    }

    /// The parts of the temporary supports in place.
    pub fn prop_parts<'a>(&'a self, state: &'a State) -> impl Iterator<Item = usize> + 'a {
        self.supports.iter().zip(&state.props).filter(|(_, there)| **there).flat_map(|(x, _)| x.parts.iter().copied())
    }

    /// What stands for everything the check of step `i` uses, which makes `after` of `before`:
    /// `None` when a body there has no identity to compare. `tried`: the supports not in place
    /// that it says something about.
    pub fn basis(&self, site: &Site, before: &State, after: &State, i: usize, given: &InstallationStepsParams, tried: &[&str]) -> Option<String> {
        let step = self.steps.get(i)?;
        let mut h = Sha256::new();
        let mut put = |text: String| {
            h.update(text.len().to_le_bytes());
            h.update(text.as_bytes());
        };
        // Its name changes nothing.
        let said = InstallationStep { name: None, ..step.given.clone() };
        put(serde_json::to_string(&said).ok()?);
        put(format!("{:?}", site.tolerance));
        put(serde_json::to_string(&given.contacts).ok()?);
        let paths = |parts: &[usize]| -> Vec<Vec<u64>> { parts.iter().filter_map(|p| Some(site.atoms.get(*p)?.path.clone())).collect() };
        // Each support in place, placed or taken away here, or tried: what it is made of.
        let mut props: Vec<usize> = Vec::new();
        for (x, support) in self.supports.iter().enumerate() {
            let (there, changes) = (before.props.get(x) == Some(&true), step.supports.contains(&x));
            if there || changes || tried.contains(&support.name.as_str()) {
                put(format!("{:?} {:?} {there} {changes}", support.name, paths(&support.parts)));
                props.extend(&support.parts);
            }
        }
        let holding = before.grips();
        let mut tools: Vec<usize> = Vec::new();
        for g in std::iter::once(i).chain(holding.iter().copied()) {
            let step = self.steps.get(g)?;
            put(serde_json::to_string(&step.given.grip).ok()?);
            put(format!("{:?}", step.grip.as_ref().map(|g| paths(&g.on))));
            tools.extend(step.grip.iter().flat_map(|g| &g.tools));
        }
        // Which of them holds a part, not the number of its step.
        let hold = |a: usize| before.held.get(a).copied().flatten().map(|h| (h.by, holding.iter().position(|g| *g == h.step)));
        for (a, atom) in site.atoms.iter().enumerate() {
            let there = before.here.get(a) == Some(&true) || step.parts.contains(&a) || props.contains(&a);
            if !there && !tools.contains(&a) {
                continue;
            }
            put(format!("{:?} {:?} {:?} {there}", atom.path, self.roles.get(a) == Some(&PartRole::Fixture), hold(a)));
            put(format!("{:?}", atom.mass));
            for b in &atom.bodies {
                put(site.body(*b)?.geometry_key()?.to_string());
            }
        }
        // What is one piece, not which pair of it is tied.
        for state in [before, after] {
            for piece in pieces(&state.here, &state.ties) {
                put(format!("{:?}", paths(&piece)));
            }
            for (a, b, name) in state.joints.iter().filter_map(|j| site.moving.get(*j)) {
                put(format!("{:?} {name}", paths(&[*a, *b])));
            }
        }
        Some(h.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect())
    }
}

fn named(name: &str, what: &str) -> Result<String> {
    if name.trim().is_empty() || name.chars().count() > MAX_NAME {
        return Err(bad(CMD, format!("`{what}` must be a name of 1 to {MAX_NAME} characters")));
    }
    Ok(name.to_string())
}

/// Marks `parts` as `role`, each of which must not have another one yet.
fn claim(site: &Site, roles: &mut [PartRole], parts: &[usize], role: PartRole) -> Result<()> {
    for p in parts {
        let Some(own) = roles.get_mut(*p) else { continue };
        if *own != PartRole::Installed && *own != role {
            return Err(bad(CMD, format!("{} can only be one of a fixture, a support, a gripper and a step's part", site.label(*p))));
        }
        *own = role;
    }
    Ok(())
}

/// Straight moves, checked.
fn moves(given: Option<&Vec<[f64; 3]>>, what: &str) -> Result<Option<Vec<Vec3>>> {
    let Some(given) = given else { return Ok(None) };
    if given.is_empty() || given.len() > MAX_MOVES {
        return Err(bad(CMD, format!("`{what}` must hold 1 to {MAX_MOVES} moves")));
    }
    let read = |m: &[f64; 3]| {
        let v = Vec3::from(*m);
        let far = v.len();
        if far > 1e-9 && far <= MAX_MOVE {
            Ok(v)
        } else {
            Err(bad(CMD, format!("`{what}`: each move must be [dx, dy, dz] with a length above 0 and at most {MAX_MOVE} mm")))
        }
    };
    given.iter().map(read).collect::<Result<Vec<_>>>().map(Some)
}

fn read_step(s: &Session, site: &Site, supports: &[Support], roles: &mut [PartRole], step: &InstallationStep, i: usize) -> Result<Step> {
    use StepAction as A;
    let wrong = |why: &str| bad(CMD, format!("steps[{i}]: {why}"));
    let name = step.name.as_deref().map(|n| named(n, &format!("steps[{i}].name"))).transpose()?;
    let on_supports = matches!(step.action, A::PlaceSupport | A::RemoveSupport);
    let mut sets: Vec<Vec<usize>> = Vec::new();
    for (k, at) in step.parts.iter().flatten().enumerate() {
        let set = site.resolve(s, at, &format!("steps[{i}].parts[{k}]"))?;
        if sets.iter().flatten().any(|p| set.contains(p)) {
            return Err(wrong("a part is listed twice, or with something inside it"));
        }
        sets.push(set);
    }
    let parts: Vec<usize> = sets.iter().flatten().copied().collect();
    let mut props: Vec<usize> = Vec::new();
    for name in step.supports.iter().flatten() {
        let at = supports.iter().position(|x| x.name == *name).ok_or_else(|| wrong(&format!("there is no support `{name}` in `supports`")))?;
        if props.contains(&at) {
            return Err(wrong(&format!("the support `{name}` is listed twice")));
        }
        props.push(at);
    }
    if on_supports && (props.is_empty() || !parts.is_empty()) {
        return Err(wrong("placing or taking away supports needs `supports`, and no `parts`"));
    }
    if !on_supports && (parts.is_empty() || !props.is_empty()) {
        return Err(wrong("it needs `parts`, and no `supports`"));
    }
    if step.action == A::Fasten && sets.len() < 2 {
        return Err(wrong("`fasten` joins two parts or more"));
    }
    if step.moves.is_some() && !matches!(step.action, A::Install | A::Remove) {
        return Err(wrong("only `install` and `remove` take `moves`"));
    }
    if step.keep_hold.is_some() && step.action != A::Install {
        return Err(wrong("only `install` takes `keep_hold`"));
    }
    if step.grip.is_some() && !matches!(step.action, A::Install | A::Remove | A::Hold) {
        return Err(wrong("only `install`, `remove` and `hold` take a `grip`"));
    }
    let grip = step.grip.as_ref().map(|g| read_grip(s, site, roles, g, &parts, i)).transpose()?;
    Ok(Step {
        action: step.action,
        name,
        moves: moves(step.moves.as_ref(), &format!("steps[{i}].moves"))?,
        sets,
        parts,
        supports: props,
        keep_hold: step.keep_hold == Some(true),
        grip,
        given: step.clone(),
    })
}

fn read_grip(s: &Session, site: &Site, roles: &mut [PartRole], grip: &Grip, parts: &[usize], i: usize) -> Result<Gripper> {
    let at = format!("steps[{i}].grip");
    if grip.jaws.is_empty() || grip.jaws.len() > MAX_JAWS {
        return Err(bad(CMD, format!("`{at}.jaws` must hold 1 to {MAX_JAWS} pieces")));
    }
    let (mut jaws, mut tools) = (Vec::new(), Vec::new());
    for (k, jaw) in grip.jaws.iter().enumerate() {
        let what = format!("{at}.jaws[{k}]");
        let own = jaw.name.as_deref().map(|n| named(n, &format!("{what}.name"))).transpose()?;
        let open = moves(jaw.open.map(|o| vec![o]).as_ref(), &format!("{what}.open"))?.and_then(|m| m.first().copied());
        match (jaw.min, jaw.max, &jaw.part) {
            (Some(min), Some(max), None) => {
                let (lo, hi) = (Vec3::from(min), Vec3::from(max));
                let sound = min.iter().chain(&max).all(|x| x.abs() <= MAX_MOVE) && min.iter().zip(&max).all(|(a, b)| b - a >= 1e-3);
                if !sound {
                    return Err(bad(CMD, format!("`{what}`: `max` must be above `min` on every axis, within {MAX_MOVE} mm")));
                }
                let body = solidcraft_kernel::box_solid(lo, hi)?;
                let name = own.unwrap_or_else(|| format!("jaw {}", k + 1));
                jaws.push(JawBody { name, body, bounds: Aabb3 { min: lo, max: hi }, inexact: None, open });
            }
            (None, None, Some(part)) => {
                let tool = site.resolve(s, part, &format!("{what}.part"))?;
                claim(site, roles, &tool, PartRole::Gripper)?;
                tools.extend(tool.iter().copied());
                for b in tool.iter().filter_map(|a| site.atoms.get(*a)).flat_map(|a| &a.bodies) {
                    let Some((body, seen)) = site.body(*b).zip(site.bodies.get(*b)) else { continue };
                    let name = own.as_ref().map_or_else(|| body.name.clone(), |own| format!("{own} ({})", body.name));
                    jaws.push(JawBody { name, body: body.body.clone(), bounds: seen.bounds, inexact: seen.inexact, open });
                }
            }
            _ => return Err(bad(CMD, format!("`{what}` needs either `min` and `max`, or `part`"))),
        }
    }
    let on = match &grip.on {
        None => parts.to_vec(),
        Some(listed) => {
            let mut on = Vec::new();
            for (k, part) in listed.iter().enumerate() {
                on.extend(site.resolve(s, part, &format!("{at}.on[{k}]"))?);
            }
            if on.is_empty() || on.iter().any(|p| !parts.contains(p)) {
                return Err(bad(CMD, format!("`{at}.on` must list some of the step's own parts")));
            }
            on
        }
    };
    Ok(Gripper {
        jaws,
        tools,
        on,
        approach: moves(grip.approach.as_ref(), &format!("{at}.approach"))?,
        withdraw: moves(grip.withdraw.as_ref(), &format!("{at}.withdraw"))?,
    })
}

fn read_contacts(s: &Session, site: &Site, supports: &[Support], p: &InstallationStepsParams) -> Result<Vec<Given>> {
    let listed = p.contacts.as_deref().unwrap_or_default();
    if listed.len() > super::MAX_GIVEN {
        return Err(bad(CMD, format!("`contacts` can list at most {} contacts", super::MAX_GIVEN)));
    }
    let mut out = Vec::new();
    for (i, c) in listed.iter().enumerate() {
        let sound = c.points.iter().flatten().all(|x| x.is_finite() && x.abs() <= MAX_MOVE);
        if c.points.is_empty() || c.points.len() > super::MAX_POINTS || !sound {
            return Err(bad(CMD, format!("`contacts[{i}].points` must hold 1 to {} points within {MAX_MOVE} mm", super::MAX_POINTS)));
        }
        let part = site.resolve(s, &c.part, &format!("contacts[{i}].part"))?;
        let support = match &c.on {
            Some(PartAt::Name(name)) => supports.iter().position(|x| x.name == *name),
            _ => None,
        };
        // A support's own body, however it is named, is the support.
        let on_part = |p: usize| supports.iter().position(|x| x.parts.contains(&p)).map_or(On::Part(p), On::Support);
        let on = match (&c.on, support) {
            (None, _) => vec![On::Ground],
            (_, Some(at)) => vec![On::Support(at)],
            (Some(at), None) => site.resolve(s, at, &format!("contacts[{i}].on"))?.into_iter().map(on_part).collect(),
        };
        if on.iter().any(|x| matches!(x, On::Part(q) if part.contains(q))) {
            return Err(bad(CMD, format!("`contacts[{i}]`: a part can't rest on itself")));
        }
        out.push(Given { part, on, points: c.points.clone() });
    }
    Ok(out)
}
