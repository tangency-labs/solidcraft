//! Whether parts and the gripper that carries them get where a step takes them. Each straight
//! move is checked over its whole length on the exact volume it sweeps
//! ([`solidcraft_kernel::swept_volume_direct`]), so nothing is passed through between samples.

use std::borrow::Cow;

use cad_geom::vec_geom::{moves_in_turn, moves_total};
use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::sweep::SolidMotion;
use solidcraft_kernel::{self as kernel, Body};

use super::sequence::{Gripper, JawBody, Sequence, State, Step};
use super::site::{Site, pieces};
use super::{Result, stop_if_cancelled};
use crate::cmd::sweep_clearance::{gap, way_reaches_into};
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
            Ok(body) => Ok(Thing { name: name.to_string(), body, bounds: bounds.moved_by(by), inexact }),
            Err(e) => Err(UncheckedStep { a: name.to_string(), b: "everything around it".into(), phase: None, why: e.to_string() }),
        }
    }

    fn jaw(jaw: &'a JawBody, by: Vec3) -> std::result::Result<Thing<'a>, UncheckedStep> {
        Thing::at(&jaw.name, &jaw.body, jaw.bounds, jaw.inexact, by)
    }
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
    /// One of the parts the gripper that comes or goes may touch.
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
    /// The parts the gripper is to hold without touching them, or anything they are fastened to.
    pub misses: Vec<usize>,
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
    parts: &'a [usize],
    /// The steps whose grippers go with the parts.
    grips: Vec<usize>,
}

/// The ways step `i` takes from `before` to `after`.
pub(super) fn reach(site: &Site, plan: &Sequence, before: &State, after: &State, i: usize) -> Result<Reach> {
    let mut out = Reach::default();
    let Some(step) = plan.steps.get(i) else { return Ok(out) };
    // The grippers that hold on from an earlier step: those that let go in this one, and those
    // that keep some of what they hold.
    let still = after.grips();
    let (keeping, ending): (Vec<usize>, Vec<usize>) = before.grips().into_iter().partition(|g| still.contains(g));
    let own = step.grip.as_ref().map(|_| i);
    let away = moves_total(step.moves.as_deref().unwrap_or_default());
    let mut way = Way { site, plan, state: before, parts: &step.parts, grips: own.into_iter().collect() };
    match step.action {
        StepAction::Install => {
            way.take_hold(own, away * -1.0, after, &[], &mut out)?;
            way.carry(step, away * -1.0, &mut out)?;
            if !step.keep_hold {
                way.let_go(Vec3::ZERO, &mut out)?;
            }
        }
        StepAction::Remove => {
            // What holds the parts already goes with them.
            let held: Vec<usize> = step.parts.iter().copied().filter(|p| ending.iter().any(|g| before.grips_part(*g, *p))).collect();
            way.grips.extend(ending);
            if own.is_some() || held.is_empty() {
                way.take_hold(own, Vec3::ZERO, before, &held, &mut out)?;
            } else {
                let loose = names(site, &way.loose(before, &held));
                if !loose.is_empty() {
                    out.not_checked.push(format!("reaching, holding and letting go of {loose}: the gripper doesn't hold it, and no other is given"));
                }
            }
            way.carry(step, Vec3::ZERO, &mut out)?;
            way.let_go(away, &mut out)?;
        }
        StepAction::Hold => way.take_hold(own, Vec3::ZERO, before, &[], &mut out)?,
        StepAction::Release => {
            way.grips = ending;
            way.let_go(Vec3::ZERO, &mut out)?;
        }
        StepAction::Fasten | StepAction::Unfasten => out.not_checked.push("the way in for a tool that joins or parts them".into()),
        StepAction::PlaceSupport | StepAction::RemoveSupport => out.not_checked.push("the way the support takes in or out".into()),
    }
    for g in keeping {
        let (left, kept): (Vec<usize>, Vec<usize>) =
            (0..before.held.len()).filter(|p| before.grips_part(g, *p)).partition(|p| step.parts.contains(p));
        if !left.is_empty() {
            let (left, kept) = (names(site, &left), names(site, &kept));
            out.not_checked
                .push(format!("the gripper letting go of {left}: it still holds {kept}, and how it opens for one of them alone is not known"));
        }
    }
    Ok(out)
}

fn names(site: &Site, parts: &[usize]) -> String {
    parts.iter().map(|p| site.label(*p)).collect::<Vec<_>>().join(", ")
}

/// What the gripper of step `g` touches where it holds the parts in place.
pub(super) fn holds(site: &Site, plan: &Sequence, state: &State, g: usize) -> Result<Vec<StepContact>> {
    let mut out = Reach::default();
    let way = Way { site, plan, state, parts: &[], grips: vec![g] };
    if let Some(grip) = plan.gripper(g) {
        let around = way.around(Some((g, &[])), Vec3::ZERO, &mut out);
        let closed = jaws(grip, Vec3::ZERO, false, |_| Vec3::ZERO, &mut out);
        way.touch(&closed, &around, &mut out)?;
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
    /// The step's parts that nothing in `touched` is, or is one piece with in `state`.
    fn loose(&self, state: &State, touched: &[usize]) -> Vec<usize> {
        let mut out = Vec::new();
        for piece in pieces(&state.here, &state.ties) {
            if !piece.iter().any(|p| touched.contains(p)) {
                out.extend(piece.iter().copied().filter(|p| self.parts.contains(p)));
            }
        }
        out
    }

    /// The gripper of step `grip` comes to the parts, which are `at` their place moved by it, and
    /// takes hold of all but those `held` already. `joined`: where they are all in place.
    fn take_hold(&self, grip: Option<usize>, at: Vec3, joined: &State, held: &[usize], out: &mut Reach) -> Result<()> {
        let Some((g, grip)) = grip.and_then(|g| Some((g, self.plan.gripper(g)?))) else {
            out.not_checked.push("reaching the parts, holding them and letting go: no gripper is given".into());
            return Ok(());
        };
        let around = self.around(Some((g, &[])), at, out);
        match &grip.approach {
            Some(moves) => {
                for (from, by) in moves_in_turn(at - moves_total(moves), moves) {
                    let open = jaws(grip, from, true, |_| by, out);
                    self.pass(Phase::Approach, by, &open, &around, out)?;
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
        let mut touched = self.touch(&closed, &around, out)?;
        touched.extend(held);
        out.misses = self.loose(joined, &touched);
        Ok(())
    }

    /// The parts move as `step` says, the grippers with them.
    fn carry(&self, step: &Step, start: Vec3, out: &mut Reach) -> Result<()> {
        let Some(moves) = &step.moves else {
            let way = if step.action == StepAction::Remove { "out" } else { "in" };
            out.not_checked.push(format!("the way {way}: no `moves` are given"));
            return Ok(());
        };
        let around = self.around(None, start, out);
        for (from, by) in moves_in_turn(start, moves) {
            let mut movers: Vec<Mover> = Vec::new();
            for (_, b) in self.own() {
                let Some((body, seen)) = self.site.body(b).zip(self.site.bodies.get(b)) else { continue };
                if let Some(thing) = out.keep(Thing::at(&body.name, &body.body, seen.bounds, seen.inexact, from)) {
                    movers.push(Mover { thing, by, jaw: false, opens: false, in_place: Some(&body.body) });
                }
            }
            for grip in self.grips.iter().filter_map(|g| self.plan.gripper(*g)) {
                movers.extend(jaws(grip, from, false, |_| by, out));
            }
            self.pass(Phase::Carry, by, &movers, &around, out)?;
        }
        Ok(())
    }

    /// The grippers open and go, one after the other, with the parts `at` their place moved by it.
    fn let_go(&self, at: Vec3, out: &mut Reach) -> Result<()> {
        for (n, g) in self.grips.iter().enumerate() {
            let Some(grip) = self.plan.gripper(*g) else { continue };
            // Those before it have gone, the others still hold.
            let around = self.around(Some((*g, self.grips.get(..n).unwrap_or_default())), at, out);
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
            for (from, by) in moves_in_turn(at, moves) {
                let open = jaws(grip, from, true, |_| by, out);
                self.pass(Phase::Withdraw, by, &open, &around, out)?;
            }
        }
        Ok(())
    }

    /// The step's own parts and their bodies.
    fn own(&self) -> impl Iterator<Item = (usize, usize)> {
        let site = self.site;
        self.parts.iter().filter_map(|p| Some((*p, site.atoms.get(*p)?))).flat_map(|(p, a)| a.bodies.iter().map(move |b| (p, *b)))
    }

    /// What is in the way: the other parts in place, the supports and the grippers that hold on.
    /// `alone`: the gripper that comes or goes by itself, and those that have gone before it. The
    /// step's own parts and the other grippers that go with them are in its way too, `at` their
    /// place moved by it.
    fn around(&self, alone: Option<(usize, &[usize])>, at: Vec3, out: &mut Reach) -> Vec<Obstacle<'a>> {
        let (site, plan, state) = (self.site, self.plan, self.state);
        let mine = |p: &usize| self.parts.contains(p);
        let there = (0..state.here.len()).filter(|p| state.here.get(*p) == Some(&true) && !mine(p)).chain(plan.prop_parts(state));
        let own = self.parts.iter().filter(|_| alone.is_some()).map(|p| (*p, at));
        let on = alone.and_then(|(g, _)| plan.gripper(g)).map(|grip| grip.on.as_slice()).unwrap_or_default();
        let mut all: Vec<Obstacle> = Vec::new();
        let parts = there.map(|p| (p, Vec3::ZERO)).chain(own).filter_map(|(p, by)| Some((p, by, site.atoms.get(p)?)));
        for (p, by, b) in parts.flat_map(|(p, by, a)| a.bodies.iter().map(move |b| (p, by, *b))) {
            let Some((body, seen)) = site.body(b).zip(site.bodies.get(b)) else { continue };
            let made = out.keep(Thing::at(&body.name, &body.body, seen.bounds, seen.inexact, by));
            all.extend(made.map(|thing| Obstacle { thing, part: Some(p), target: on.contains(&p) }));
        }
        let firm = state.grips().into_iter().filter(|g| !self.grips.contains(g)).map(|g| (g, Vec3::ZERO));
        let with = self.grips.iter().filter(|g| alone.is_some_and(|(own, gone)| **g != own && !gone.contains(g))).map(|g| (*g, at));
        for (grip, by) in firm.chain(with).filter_map(|(g, by)| Some((plan.gripper(g)?, by))) {
            for jaw in &grip.jaws {
                all.extend(out.keep(Thing::jaw(jaw, by)).map(|thing| Obstacle { thing, part: None, target: false }));
            }
        }
        all
    }

    fn near(&self, a: &Mover, b: &Obstacle) -> bool {
        box_gap(&a.thing.bounds.swept_by(a.by), &b.thing.bounds) <= self.site.tolerance
    }

    /// Lists the pieces of a closed gripper that touch the parts it may touch, and gives those parts.
    fn touch(&self, closed: &[Mover], around: &[Obstacle], out: &mut Reach) -> Result<Vec<usize>> {
        let mut touched = Vec::new();
        for (jaw, part) in closed.iter().flat_map(|j| around.iter().filter(|o| o.target).map(move |o| (j, o))) {
            stop_if_cancelled()?;
            let exact = jaw.thing.inexact.is_none() && part.thing.inexact.is_none();
            if exact && self.near(jaw, part) && gap(&jaw.thing.body, &part.thing.body).is_ok_and(|d| d <= self.site.tolerance) {
                touched.extend(part.part);
                let (part, on) = (part.part.map(|p| self.site.label(p)).unwrap_or_default(), jaw.thing.name.clone());
                out.grip.push(StepContact { part, on, kind: ContactKind::Hold, min: None, max: None });
            }
        }
        Ok(touched)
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
        if way_reaches_into(volume, &m.thing.body, &o.thing.body)? {
            // A press fit overlaps where it sits: how far in it may start is not known.
            if let Some(seated) = m.in_place.filter(|_| o.part.is_some())
                && way_reaches_into(std::slice::from_ref(seated), seated, &o.thing.body)?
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
