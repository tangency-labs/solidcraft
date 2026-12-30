//! Whether parts and the gripper that carries them get where a step takes them. Each straight
//! move is checked over its whole length on the exact volume it sweeps
//! ([`solidcraft_kernel::swept_volume_direct`]), so nothing is passed through between samples.

use std::borrow::Cow;

use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::sweep::SolidMotion;
use solidcraft_kernel::{self as kernel, Body};

use super::sequence::{Gripper, JawBody, Sequence, State, Step};
use super::site::Site;
use super::{Result, stop_if_cancelled};
use crate::cmd::sweep_clearance::{gap, parts_share_volume};
use crate::schema::installation_steps::{BlockedHow, Blocker, ContactKind, Phase, PhaseCheck, StepAction, StepContact, UncheckedStep};

/// A body where it is when a stretch starts.
struct Thing<'a> {
    name: String,
    body: Cow<'a, Body>,
    bounds: Aabb3,
    /// Why it can't be measured exactly: a mesh or an open surface.
    inexact: Option<&'static str>,
}

impl<'a> Thing<'a> {
    /// `body`, moved by `by` from where it is.
    fn at(name: &str, body: &'a Body, bounds: Aabb3, inexact: Option<&'static str>, by: Vec3) -> std::result::Result<Thing<'a>, UncheckedStep> {
        let placed = if by.len() <= 0.0 { Ok(Cow::Borrowed(body)) } else { kernel::transform(body, by, Vec3::ZERO, Vec3::Z, 0.0).map(Cow::Owned) };
        match placed {
            Ok(body) => Ok(Thing { name: name.to_string(), body, bounds: moved(&bounds, by), inexact }),
            Err(e) => Err(UncheckedStep { a: name.to_string(), b: "everything around it".into(), phase: None, why: e.to_string() }),
        }
    }

    fn jaw(jaw: &'a JawBody, by: Vec3) -> std::result::Result<Thing<'a>, UncheckedStep> {
        Thing::at(&jaw.name, &jaw.body, jaw.bounds, jaw.inexact, by)
    }
}

fn moved(bounds: &Aabb3, by: Vec3) -> Aabb3 {
    Aabb3 { min: bounds.min + by, max: bounds.max + by }
}

/// A body that moves.
struct Mover<'a> {
    thing: Thing<'a>,
    by: Vec3,
    /// A piece of the gripper: it may touch only the parts it holds.
    jaw: bool,
    /// It opens to let go.
    opens: bool,
    /// The same body where the design has it, for a part on its way there.
    in_place: Option<&'a Body>,
}

/// A body in the way.
struct Obstacle<'a> {
    thing: Thing<'a>,
    /// The part it is of: `None` for a piece of another gripper.
    part: Option<usize>,
    /// One of the parts the gripper holds.
    target: bool,
}

/// What the ways of a step come to.
#[derive(Default)]
pub(super) struct Reach {
    pub path: Vec<PhaseCheck>,
    pub unchecked: Vec<UncheckedStep>,
    pub not_checked: Vec<String>,
    /// The pieces of the gripper that touch the parts they hold.
    pub grip: Vec<StepContact>,
    /// The gripper touches none of the parts it is to hold.
    pub misses: bool,
}

impl Reach {
    /// `made`, or a line on why it can't be checked.
    fn keep<T>(&mut self, made: std::result::Result<T, UncheckedStep>) -> Option<T> {
        made.map_err(|row| self.doubt(row)).ok()
    }

    fn doubt(&mut self, row: UncheckedStep) {
        if !self.unchecked.contains(&row) {
            self.unchecked.push(row);
        }
    }
}

/// The parts of a step and what carries them, among what is in place.
struct Way<'a> {
    site: &'a Site,
    plan: &'a Sequence,
    state: &'a State,
    parts: Vec<usize>,
    /// The grippers that go with the parts.
    grips: Vec<&'a Gripper>,
}

/// The ways step `i` takes from `before` to `after`.
pub(super) fn reach(site: &Site, plan: &Sequence, before: &State, after: &State, i: usize) -> Result<Reach> {
    let mut out = Reach::default();
    let Some(step) = plan.steps.get(i) else { return Ok(out) };
    // The grippers that hold on from an earlier step and let go in this one.
    let ending: Vec<usize> = before.grips.iter().copied().filter(|g| !after.grips.contains(g)).collect();
    let own = step.grip.as_ref();
    let away = step.moves.iter().flatten().fold(Vec3::ZERO, |sum, m| sum + *m);
    let way = Way { site, plan, state: before, parts: step.parts.clone(), grips: own.into_iter().collect() };
    match step.action {
        StepAction::Install => {
            way.take_hold(own, away * -1.0, &mut out)?;
            way.carry(step, away * -1.0, &mut out)?;
            if !step.keep_hold {
                way.let_go(Vec3::ZERO, &mut out)?;
            }
        }
        StepAction::Remove => {
            // What holds the parts already goes with them.
            let mut way = way;
            way.grips.extend(ending.iter().filter_map(|g| plan.steps.get(*g)?.grip.as_ref()));
            if own.is_some() || way.grips.is_empty() {
                way.take_hold(own, Vec3::ZERO, &mut out)?;
            }
            way.carry(step, Vec3::ZERO, &mut out)?;
            way.let_go(away, &mut out)?;
        }
        StepAction::Hold => way.take_hold(own, Vec3::ZERO, &mut out)?,
        StepAction::Release => {
            for g in ending {
                if let Some(way) = Way::holding(site, plan, before, g) {
                    way.let_go(Vec3::ZERO, &mut out)?;
                }
            }
        }
        StepAction::Fasten | StepAction::Unfasten => out.not_checked.push("the way in for a tool that joins or parts them".into()),
        StepAction::PlaceSupport | StepAction::RemoveSupport => out.not_checked.push("the way the support takes in or out".into()),
    }
    Ok(out)
}

/// What the gripper of step `g` touches where it holds the parts in place.
pub(super) fn holds(site: &Site, plan: &Sequence, state: &State, g: usize) -> Result<Vec<StepContact>> {
    let mut out = Reach::default();
    if let Some(way) = Way::holding(site, plan, state, g) {
        for grip in &way.grips {
            let around = way.around_the_gripper(Vec3::ZERO, grip, &mut out);
            let closed = jaws(grip, Vec3::ZERO, false, |_| Vec3::ZERO, &mut out);
            way.touch(&closed, &around, &mut out)?;
        }
    }
    Ok(out.grip)
}

/// The gripper's pieces moved by `at`, opened or not, and how each moves on from there.
fn jaws<'a>(grip: &'a Gripper, at: Vec3, opened: bool, by: impl Fn(Vec3) -> Vec3, out: &mut Reach) -> Vec<Mover<'a>> {
    let mut all = Vec::new();
    for jaw in &grip.jaws {
        let open = jaw.open.unwrap_or(Vec3::ZERO);
        if let Some(thing) = out.keep(Thing::jaw(jaw, if opened { at + open } else { at })) {
            all.push(Mover { thing, by: by(open), jaw: true, opens: jaw.open.is_some(), in_place: None });
        }
    }
    all
}

impl<'a> Way<'a> {
    /// The gripper of step `g` where it holds what is left of that step's parts in place.
    fn holding(site: &'a Site, plan: &'a Sequence, state: &'a State, g: usize) -> Option<Way<'a>> {
        let step = plan.steps.get(g)?;
        let parts = step.parts.iter().copied().filter(|p| state.here.get(*p) == Some(&true)).collect();
        Some(Way { site, plan, state, parts, grips: vec![step.grip.as_ref()?] })
    }

    /// The gripper comes to the parts, which are `at` their place moved by it, and takes hold.
    fn take_hold(&self, grip: Option<&Gripper>, at: Vec3, out: &mut Reach) -> Result<()> {
        let Some(grip) = grip else {
            out.not_checked.push("reaching the parts, holding them and letting go: no gripper is given".into());
            return Ok(());
        };
        let around = self.around_the_gripper(at, grip, out);
        match &grip.approach {
            Some(moves) => {
                let mut from = at - moves.iter().fold(Vec3::ZERO, |sum, m| sum + *m);
                for by in moves {
                    let open = jaws(grip, from, true, |_| *by, out);
                    self.pass(Phase::Approach, *by, &open, &around, out)?;
                    from += *by;
                }
            }
            None => out.not_checked.push("the gripper's way to the parts: no `approach` is given".into()),
        }
        // It closes, and is where it holds them.
        let closed = jaws(grip, at, false, |_| Vec3::ZERO, out);
        let mut closing = jaws(grip, at, true, |open| open * -1.0, out);
        closing.retain(|j| j.opens);
        closing.extend(jaws(grip, at, false, |_| Vec3::ZERO, out));
        self.pass(Phase::Grip, Vec3::ZERO, &closing, &around, out)?;
        self.touch(&closed, &around, out)?;
        out.misses = out.grip.is_empty();
        Ok(())
    }

    /// The parts move as `step` says, the grippers with them.
    fn carry(&self, step: &Step, start: Vec3, out: &mut Reach) -> Result<()> {
        let Some(moves) = &step.moves else {
            let way = if step.action == StepAction::Remove { "out" } else { "in" };
            out.not_checked.push(format!("the way {way}: no `moves` are given"));
            return Ok(());
        };
        let around = self.around(out);
        let mut from = start;
        for by in moves {
            let mut movers: Vec<Mover> = Vec::new();
            for (_, b) in self.own() {
                let Some((body, seen)) = self.site.body(b).zip(self.site.bodies.get(b)) else { continue };
                if let Some(thing) = out.keep(Thing::at(&body.name, &body.body, seen.bounds, seen.inexact, from)) {
                    movers.push(Mover { thing, by: *by, jaw: false, opens: false, in_place: Some(&body.body) });
                }
            }
            for grip in &self.grips {
                movers.extend(jaws(grip, from, false, |_| *by, out));
            }
            self.pass(Phase::Carry, *by, &movers, &around, out)?;
            from += *by;
        }
        Ok(())
    }

    /// The grippers open and go, one after the other, with the parts `at` their place moved by it.
    fn let_go(&self, at: Vec3, out: &mut Reach) -> Result<()> {
        for grip in &self.grips {
            let around = self.around_the_gripper(at, grip, out);
            if grip.jaws.iter().any(|j| j.open.is_none()) {
                out.not_checked.push("letting go, and sliding along the parts while coming and going: a piece of the gripper has no `open`".into());
            }
            let mut opening = jaws(grip, at, false, |open| open, out);
            opening.retain(|j| j.opens);
            if !opening.is_empty() {
                self.pass(Phase::Release, Vec3::ZERO, &opening, &around, out)?;
            }
            let Some(moves) = &grip.withdraw else {
                out.not_checked.push("the gripper's way out: no `withdraw` is given".into());
                continue;
            };
            let mut from = at;
            for by in moves {
                let open = jaws(grip, from, true, |_| *by, out);
                self.pass(Phase::Withdraw, *by, &open, &around, out)?;
                from += *by;
            }
        }
        Ok(())
    }

    /// The step's own parts and their bodies.
    fn own(&self) -> impl Iterator<Item = (usize, usize)> {
        let site = self.site;
        self.parts.iter().filter_map(|p| Some((*p, site.atoms.get(*p)?))).flat_map(|(p, a)| a.bodies.iter().map(move |b| (p, *b)))
    }

    /// Everything in place that isn't the step's own: parts, supports and the grippers that hold on.
    fn around(&self, out: &mut Reach) -> Vec<Obstacle<'a>> {
        let (site, plan, state) = (self.site, self.plan, self.state);
        let there = (0..state.here.len()).filter(|p| state.here.get(*p) == Some(&true) && !self.parts.contains(p));
        let mut all: Vec<Obstacle> = Vec::new();
        let parts = there.chain(plan.prop_parts(state)).filter_map(|p| Some((p, site.atoms.get(p)?)));
        for (p, b) in parts.flat_map(|(p, a)| a.bodies.iter().map(move |b| (p, b))) {
            let Some((body, seen)) = site.body(*b).zip(site.bodies.get(*b)) else { continue };
            let made = out.keep(Thing::at(&body.name, &body.body, seen.bounds, seen.inexact, Vec3::ZERO));
            all.extend(made.map(|thing| Obstacle { thing, part: Some(p), target: false }));
        }
        let holding = state.grips.iter().filter_map(|g| plan.steps.get(*g)?.grip.as_ref());
        for jaw in holding.filter(|g| !self.grips.iter().any(|own| std::ptr::eq(*own, *g))).flat_map(|g| &g.jaws) {
            all.extend(out.keep(Thing::jaw(jaw, Vec3::ZERO)).map(|thing| Obstacle { thing, part: None, target: false }));
        }
        all
    }

    /// [`Way::around`], and the step's own parts `at` their place moved by it.
    fn around_the_gripper(&self, at: Vec3, grip: &Gripper, out: &mut Reach) -> Vec<Obstacle<'a>> {
        let mut all = self.around(out);
        for (p, b) in self.own() {
            let Some((body, seen)) = self.site.body(b).zip(self.site.bodies.get(b)) else { continue };
            let made = out.keep(Thing::at(&body.name, &body.body, seen.bounds, seen.inexact, at));
            all.extend(made.map(|thing| Obstacle { thing, part: Some(p), target: grip.on.contains(&p) }));
        }
        all
    }

    fn near(&self, a: &Mover, b: &Obstacle) -> bool {
        let start = a.thing.bounds;
        box_gap(&start.union(&moved(&start, a.by)), &b.thing.bounds) <= self.site.tolerance
    }

    /// Lists the pieces of a closed gripper that touch the parts it holds.
    fn touch(&self, closed: &[Mover], around: &[Obstacle], out: &mut Reach) -> Result<()> {
        for (jaw, part) in closed.iter().flat_map(|j| around.iter().filter(|o| o.target).map(move |o| (j, o))) {
            stop_if_cancelled()?;
            let exact = jaw.thing.inexact.is_none() && part.thing.inexact.is_none();
            if exact && self.near(jaw, part) && gap(&jaw.thing.body, &part.thing.body).is_ok_and(|d| d <= self.site.tolerance) {
                let (part, on) = (part.part.map(|p| self.site.label(p)).unwrap_or_default(), jaw.thing.name.clone());
                out.grip.push(StepContact { part, on, kind: ContactKind::Hold, min: None, max: None });
            }
        }
        Ok(())
    }

    /// One stretch: every mover against everything around it. What can't be told is listed, and
    /// the rest goes on.
    fn pass(&self, phase: Phase, translate: Vec3, movers: &[Mover], around: &[Obstacle], out: &mut Reach) -> Result<()> {
        let mut stopped_by: Vec<Blocker> = Vec::new();
        for m in movers {
            // Worked out for the first body the box of the way comes near.
            let mut volume: Option<std::result::Result<Vec<Body>, String>> = None;
            for o in around.iter().filter(|o| self.near(m, o)) {
                stop_if_cancelled()?;
                let doubt = |why: String| UncheckedStep { a: m.thing.name.clone(), b: o.thing.name.clone(), phase: Some(phase), why };
                if let Some(why) = m.thing.inexact.or(o.thing.inexact) {
                    out.doubt(doubt(why.to_string()));
                    continue;
                }
                let found = match volume.get_or_insert_with(|| swept(&m.thing.body, m.by)) {
                    Ok(parts) => self.meets(phase, m, parts, o),
                    Err(why) => Err(format!("what it passes through could not be worked out: {why}")),
                };
                match found {
                    Ok(Some(how)) => {
                        let row = Blocker { moving: m.thing.name.clone(), gripper: m.jaw, body: o.thing.name.clone(), how };
                        if !stopped_by.contains(&row) {
                            stopped_by.push(row);
                        }
                    }
                    Ok(None) => {}
                    Err(why) => out.doubt(doubt(why)),
                }
            }
        }
        out.path.push(PhaseCheck { phase, translate: translate.into(), requested_mm: translate.len(), stopped_by });
        Ok(())
    }

    /// How `m`, which passes through `volume`, meets `o`: `None` when it may go on.
    fn meets(&self, phase: Phase, m: &Mover, volume: &[Body], o: &Obstacle) -> std::result::Result<Option<BlockedHow>, String> {
        if parts_share_volume(volume, &o.thing.body)? {
            // A press fit overlaps where it sits: how far in it may start is not known.
            if let Some(seated) = m.in_place.filter(|_| o.part.is_some())
                && parts_share_volume(std::slice::from_ref(seated), &o.thing.body)?
            {
                return Err("they overlap where the part sits, so its way past it can't be told".into());
            }
            return Ok(Some(BlockedHow::Overlaps));
        }
        // A part may slide along another. A piece of the gripper may touch what it holds, but once
        // it has opened it has to be clear of it.
        let coming = matches!(phase, Phase::Approach | Phase::Withdraw);
        if !m.jaw || o.target && !(coming && m.opens) {
            return Ok(None);
        }
        for part in volume {
            if gap(part, &o.thing.body)? <= self.site.tolerance {
                return Ok(Some(BlockedHow::Touches));
            }
        }
        Ok(None)
    }
}

/// The solid `body` passes through on the way, in one piece or several.
fn swept(body: &Body, by: Vec3) -> std::result::Result<Vec<Body>, String> {
    if by.len() <= 0.0 {
        return Ok(vec![body.clone()]);
    }
    let motion = SolidMotion::Slide { by };
    match kernel::swept_volume_direct(body, &motion) {
        Ok(volume) => Ok(vec![volume]),
        Err(e) => kernel::swept_parts(body, &motion).map_err(|_| e.to_string()),
    }
}
