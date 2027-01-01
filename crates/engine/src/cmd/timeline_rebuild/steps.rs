//! The bodies of `cmd/timeline_rebuild.rs` read as a blank and what was done to it (#37827). What
//! can be taken off a body is [`cad_geom::peel`]'s to find and the kernel's to close
//! ([`solidcraft_kernel::delete_faces`]); once nothing is left to take off, the rest is the blank,
//! read as any straight or turned part is. The features are then put back in the other order, as
//! commands on sketches that hang on what is known of the body: its sizes, and the floors and
//! faces the features before made.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::blank::{self, Blank as Frame};
use cad_geom::circle_points::{HoleRing, hole_ring};
use cad_geom::hollow;
use cad_geom::leaning;
use cad_geom::peel::{self, Blend, BlendSize, Boss, Cut, Hole, Seat};
use cad_geom::plane_geom::PlaneGeom;
use cad_geom::prism::{self, Lowest, Profile};
use cad_geom::prism_rules::{Measure, Size};
use cad_geom::repeats::{self, Row, Rows};
use cad_geom::ribs::{self, Gusset, Ribs};
use cad_geom::shell::Shell;
use cad_geom::turned::{self, Axis, HalfSection, Shape, Tolerance};
use cad_values::{Plane, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_kernel::Body;

use super::straight::{self, Held, Place, Straight};
use super::{EXACT, Names, cancelled, dimensions, shell_of, turned_commands, xyz};
use crate::Result;
use crate::params::bad;
use crate::schema::timeline_rebuild::{
    DimensionKind, NeutralChoice, PlanCommand, PlanMeasure, PlanPlace, PlanStep, PlanUnresolved, ProposedDimension, StepKind, StepStatus,
    TimelineChoices, TimelineEnd, TimelineRepeats, TimelineStock,
};

mod housing;

use housing::{Drafted, Hollowed};

/// The most features a body is taken apart into.
pub(super) const MAX_STEPS: usize = 500;

/// Something taken off a body, with its faces numbered as the body's.
enum Piece {
    Blend(Blend),
    /// Alike, on one face.
    Holes(Vec<Hole>),
    Cut(Box<Cut>),
    Boss(Box<Boss>),
    /// Thin walls with their tops at one height.
    Ribs(Box<Ribs>),
    /// A thin wall with an edge that runs down.
    Gusset(Box<Gusset>),
    /// A cavity with walls of one thickness.
    Hollow(Box<Hollowed>),
    /// Walls that lean: they are not taken off but made upright.
    Draft(Box<Drafted>),
}

impl Piece {
    /// What sort of piece it is: two sorts may be made of the same faces.
    fn sort(&self) -> u8 {
        match self {
            Piece::Blend(_) => 0,
            Piece::Holes(_) => 1,
            Piece::Cut(_) => 2,
            Piece::Boss(_) => 3,
            Piece::Ribs(_) => 4,
            Piece::Gusset(_) => 5,
            Piece::Hollow(_) => 6,
            Piece::Draft(_) => 7,
        }
    }
}

struct Taken {
    piece: Piece,
    faces: Vec<usize>,
    /// Which of the shells it was found on.
    stage: usize,
}

impl Taken {
    /// The faces that are gone without it.
    fn removed(&self) -> &[usize] {
        if matches!(self.piece, Piece::Draft(_)) { &[] } else { &self.faces }
    }
}

/// What is left of a body once everything found is off it.
pub(super) enum Blank {
    Straight(Box<Straight>),
    Turned(Box<HalfSection>),
    /// A body the design has features of.
    Kept,
    /// Nothing that can be read.
    Base,
}

/// A body taken apart.
pub(super) struct Peeled {
    pub blank: Blank,
    /// The blank as a body.
    pub rest: Body,
    /// What the blank can be read as.
    pub stocks: Vec<TimelineStock>,
    /// The faces no feature accounts for, with why.
    pub left: Vec<PlanUnresolved>,
    /// In the order they came off.
    taken: Vec<Taken>,
    /// The body's faces as they are, then as each draft left them once it was undone.
    stages: Vec<Shell>,
}

/// What to take a body apart by.
pub(super) struct Asked<'a> {
    /// The blank's direction or axis.
    pub axis: Option<Axis>,
    pub drive: &'a [String],
    pub choices: &'a TimelineChoices,
    /// The earlier state of the body to stop at.
    pub onto: Option<&'a Shell>,
    pub own: &'a Plane,
    pub name: &'a str,
}

struct Peel<'a> {
    source: &'a Shell,
    tol: Tolerance,
    asked: &'a Asked<'a>,
    cmd: &'a str,
    body: Body,
    shell: Shell,
    /// For each face of `shell` those of `source` that lie in it.
    of: Vec<Vec<usize>>,
    taken: Vec<Taken>,
    /// The source's faces that are off it.
    gone: BTreeSet<usize>,
    /// As [`Peeled::stages`].
    stages: Vec<Shell>,
    /// What did not close, by its sort and faces, since something last did.
    refused: BTreeMap<(u8, Vec<usize>), String>,
}

/// What can come off, in the order to try it.
#[derive(Default)]
struct Found {
    /// Rounds, bevels, holes and what has a wall all round.
    first: Vec<Vec<Piece>>,
    /// Thin walls, and what stands in a cavity or cuts through its walls.
    inside: Vec<Vec<Piece>>,
    /// Cavities with walls of one thickness.
    hollow: Vec<Vec<Piece>>,
    /// Of the first, what belongs to such a cavity: it waits until that is off or cannot be.
    held: Vec<Vec<Piece>>,
    /// What is open at a side, and what stands on a face.
    then: Vec<Vec<Piece>>,
    /// Walls that lean.
    drafts: Vec<Vec<Piece>>,
}

/// Takes `body` apart.
pub(super) fn peel(body: &Body, source: &Shell, tol: Tolerance, asked: &Asked<'_>, cmd: &str) -> Result<Peeled> {
    let mut p = Peel::new(body, source, tol, asked, cmd);
    let whole = asked.choices.stock == Some(TimelineStock::Box);
    let (mut stocks, mut around) = (Vec::new(), false);
    while p.taken.len() < MAX_STEPS {
        cancelled(cmd)?;
        if asked.onto.is_some_and(|o| p.shell.unlike(o, &p.tol).iter().all(Vec::is_empty)) {
            return Ok(p.done(Blank::Kept, stocks));
        }
        let Found { first, inside, hollow, held, then, drafts } = p.candidates();
        if p.any(first)? {
            continue;
        }
        // With what is closed all round off, a body one profile explains is a blank, unless only
        // its box is to be.
        let blank = if asked.onto.is_none() { p.blank()? } else { None };
        // A cavity all the way through is part of the profile, and its rounds are as any others.
        if blank.is_none() && (p.any(inside)? || p.any(hollow)?) || p.any(held)? {
            continue;
        }
        let cuts = p.open_ones(&then);
        // What stands on the blank could have been left by a cut round it.
        around |= cuts && then.iter().flatten().any(|p| matches!(p, Piece::Boss(_)));
        if let Some(blank) = &blank
            && stocks.is_empty()
        {
            stocks.push(TimelineStock::Outline);
            if (cuts || around) && matches!(blank, Blank::Straight(_)) {
                stocks.push(TimelineStock::Box);
            }
        }
        match blank {
            Some(blank) if !whole || !cuts => return Ok(p.done(blank, stocks)),
            _ if p.any(then)? => {}
            Some(blank) => return Ok(p.done(blank, stocks)),
            None if p.any(drafts)? => {}
            None => break,
        }
    }
    Ok(p.done(Blank::Base, stocks))
}

impl<'a> Peel<'a> {
    fn new(body: &Body, source: &'a Shell, tol: Tolerance, asked: &'a Asked<'a>, cmd: &'a str) -> Self {
        Peel {
            source,
            tol,
            asked,
            cmd,
            body: body.clone(),
            shell: source.clone(),
            of: (0..source.faces.len()).map(|f| vec![f]).collect(),
            taken: Vec::new(),
            gone: BTreeSet::new(),
            stages: vec![source.clone()],
            refused: BTreeMap::new(),
        }
    }

    /// `f` of the shell by the number of the source's first face in it.
    fn first(&self, f: usize) -> Option<usize> {
        self.of.get(f)?.first().copied()
    }

    /// The source's faces that `faces` of the shell stand for.
    fn all(&self, faces: &[usize]) -> Vec<usize> {
        let mut out: Vec<usize> = faces.iter().filter_map(|&f| self.of.get(f)).flatten().copied().collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// What can come off. A bore about the axis the part may turn about waits with what is open.
    fn candidates(&self) -> Found {
        let hollows = hollow::hollows(&self.shell, &self.tol);
        let (mut first, mut then) = (Vec::new(), Vec::new());
        first.extend(peel::blends(&self.shell, &self.tol).into_iter().map(|b| vec![Piece::Blend(b)]));
        let mut groups: Vec<Vec<Hole>> = Vec::new();
        let holes = peel::holes(&self.shell, &self.tol);
        let bored: Vec<Vec<usize>> = holes.iter().map(|h| h.faces.clone()).collect();
        for hole in holes {
            let same = groups.iter_mut().find(|g| g.first().is_some_and(|h| h.alike(&hole, &self.tol)));
            match same {
                Some(group) => group.push(hole),
                None => groups.push(vec![hole]),
            }
        }
        // Together, else one by one.
        let ways = |g: Vec<Hole>| {
            let each: Vec<Piece> = if g.len() > 1 { g.iter().map(|h| Piece::Holes(vec![h.clone()])).collect() } else { Vec::new() };
            std::iter::once(Piece::Holes(g)).chain(each).collect::<Vec<_>>()
        };
        for group in groups {
            let central = group.iter().any(|h| self.turns_about(&h.axis, h.diameter / 2.0));
            if central { &mut then } else { &mut first }.push(ways(group));
        }
        let (mut open, mut round) = (Vec::new(), Vec::new());
        for cut in peel::cuts(&self.shell, &self.tol) {
            // The same faces are a hole already.
            if bored.contains(&cut.faces) {
                continue;
            }
            let central = cut.faces.iter().any(|&f| match self.shell.shape(f) {
                Shape::Cylinder { origin, axis, radius, outward: false } => Axis::new(origin, axis).is_some_and(|a| self.turns_about(&a, radius)),
                _ => false,
            });
            let to = match () {
                () if !cut.walled() => &mut round,
                () if !cut.open.is_empty() => &mut open,
                () if central => &mut then,
                () => &mut first,
            };
            to.push(vec![Piece::Cut(Box::new(cut))]);
        }
        open.extend(then);
        let on: Vec<Vec<Piece>> = peel::bosses(&self.shell, &self.tol).into_iter().map(|b| vec![Piece::Boss(Box::new(b))]).collect();
        // The whole box as the blank: then the room round what stands on it is cut away.
        let (before, after) = if self.asked.choices.stock == Some(TimelineStock::Box) { (round, on) } else { (on, round) };
        open.extend(before);
        open.extend(after);
        // What touches a cavity comes off before it, and its own rounds with it.
        let cavity = |f: &usize| hollows.iter().any(|h| h.faces.contains(f));
        let own = |ways: &Vec<Piece>| {
            let mut faces = ways.iter().flat_map(Self::faces_of).peekable();
            faces.peek().is_some() && faces.all(|f| hollows.iter().any(|h| h.has(f)))
        };
        // A bore waits in a boss that does.
        let touches = |ways: &Vec<Piece>| {
            let near = |p: &Piece| self.shell.beside(&Self::faces_of(p)).iter().any(cavity);
            ways.first().is_some_and(|p| !hollows.is_empty() && matches!(p, Piece::Holes(_) | Piece::Boss(_)) || near(p))
        };
        // One that goes on into the rim is a rib only between walls about as thick.
        let (walls, flush): (Vec<Ribs>, Vec<Ribs>) = ribs::ribs(&self.shell, &self.tol).into_iter().partition(|r| !r.flush);
        let between =
            |r: &Ribs| hollows.iter().any(|h| h.thickness >= 0.5 * r.thickness && h.faces.iter().any(|f| self.shell.beside(&r.faces).contains(f)));
        let flush: Vec<Ribs> = flush.into_iter().filter(between).collect();
        let beside_rib = |ways: &Vec<Piece>| ways.iter().flat_map(Self::faces_of).any(|f| flush.iter().any(|r| r.faces.contains(&f)));
        let (divided, first): (Vec<_>, Vec<_>) = first.into_iter().partition(beside_rib);
        let (held, first) = first.into_iter().partition(own);
        let (within, then) = open.into_iter().partition(|w| !own(w) && touches(w));
        let mut inside: Vec<Vec<Piece>> = Vec::new();
        // One that ends in the open has two edges: its top is the one that looks out of the cavity.
        let (out, aside): (Vec<Ribs>, Vec<Ribs>) = walls.into_iter().partition(|r| hollows.iter().any(|h| h.opens(&self.shell, r.up, &self.tol)));
        for r in out.into_iter().chain(aside).chain(flush) {
            let each: Vec<Piece> = r.each(&self.shell, &self.tol).into_iter().map(|r| Piece::Ribs(Box::new(r))).collect();
            inside.push(std::iter::once(Piece::Ribs(Box::new(r))).chain(each).collect());
        }
        inside.extend(ribs::gussets(&self.shell, &self.tol).into_iter().map(|g| vec![Piece::Gusset(Box::new(g))]));
        inside.extend::<Vec<_>>(within);
        let then = divided.into_iter().chain::<Vec<_>>(then).collect();
        let drafts = leaning::leaning(&self.shell, &self.tol).into_iter().filter_map(|l| self.drafted(l)).map(|d| vec![Piece::Draft(Box::new(d))]);
        // What leans in a cavity comes before its walls: it may be one once that is off.
        let (walls, mut drafts): (Vec<_>, Vec<_>) = drafts.partition(own);
        drafts.extend(walls);
        let hollow =
            hollows.into_iter().filter(|h| h.clear).map(|hollow| vec![Piece::Hollow(Box::new(Hollowed { hollow, at: Vec::new() }))]).collect();
        Found { first, inside, hollow, held, then, drafts }
    }

    /// Whether a wider outer round is about the same axis.
    fn turns_about(&self, axis: &Axis, radius: f64) -> bool {
        let angle = 10.0 * self.tol.angle.max(1e-6);
        self.shell.faces.iter().any(|f| blank::is_round_it(&f.shape, axis, radius, self.tol.length, angle))
    }

    fn faces_of(piece: &Piece) -> Vec<usize> {
        match piece {
            Piece::Blend(b) => b.faces.clone(),
            Piece::Holes(h) => h.iter().flat_map(|h| h.faces.iter().copied()).collect(),
            Piece::Cut(c) => c.faces.clone(),
            Piece::Boss(b) => b.faces.clone(),
            Piece::Ribs(r) => r.faces.clone(),
            Piece::Gusset(g) => g.faces.clone(),
            Piece::Hollow(h) => h.hollow.faces.clone(),
            Piece::Draft(d) => d.walls.faces.clone(),
        }
    }

    fn left_in(&self, faces: &[usize]) -> bool {
        self.asked.choices.leave.as_ref().is_some_and(|l| l.iter().any(|f| faces.contains(f)))
    }

    fn open_ones(&self, of: &[Vec<Piece>]) -> bool {
        let open = |p: &Piece| matches!(p, Piece::Cut(_)) && !self.left_in(&self.all(&Self::faces_of(p)));
        of.iter().flatten().any(open)
    }

    /// Takes the first of `from` off that closes.
    fn any(&mut self, from: Vec<Vec<Piece>>) -> Result<bool> {
        for ways in from {
            for piece in ways {
                cancelled(self.cmd)?;
                let own = Self::faces_of(&piece);
                let faces = self.all(&own);
                let key = (piece.sort(), faces);
                if key.1.is_empty() || self.left_in(&key.1) || self.refused.contains_key(&key) {
                    continue;
                }
                match self.take(piece, &own, &key.1) {
                    Ok(()) => return Ok(true),
                    Err(why) => {
                        self.refused.insert(key, why);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Takes `piece` off, of the shell's faces `own` and the source's `faces`.
    fn take(&mut self, piece: Piece, own: &[usize], faces: &[usize]) -> std::result::Result<(), String> {
        let number = |f: usize| self.first(f);
        let hollow = if let Piece::Hollow(h) = &piece { Some(h.hollow.clone()) } else { None };
        let rooms = if let Piece::Ribs(r) = &piece { r.rooms(&self.shell, &self.tol) } else { None };
        let piece = match piece {
            Piece::Draft(d) => return self.upright(&d, own, faces),
            Piece::Blend(b) => b.renumbered(&number).map(Piece::Blend),
            Piece::Holes(h) => h.into_iter().map(|h| h.renumbered(&number)).collect::<Option<_>>().map(Piece::Holes),
            Piece::Cut(c) => c.renumbered(&number).map(|c| Piece::Cut(Box::new(c))),
            Piece::Boss(b) => b.renumbered(&number).map(|b| Piece::Boss(Box::new(b))),
            Piece::Ribs(r) => r.renumbered(&number).map(|r| Piece::Ribs(Box::new(r))),
            Piece::Gusset(g) => g.renumbered(&number).map(|g| Piece::Gusset(Box::new(g))),
            Piece::Hollow(h) => h.hollow.renumbered(&number).map(|hollow| Piece::Hollow(Box::new(Hollowed { hollow, at: Vec::new() }))),
        };
        let mut piece = piece.ok_or("a face beside it is none of the body's")?;
        let healed = match &piece {
            Piece::Ribs(r) => self.without_ribs(r, rooms.as_deref(), own, faces)?,
            _ => solidcraft_kernel::delete_faces(&self.body, own).map_err(|e| e.to_string())?,
        };
        if healed.is_surface() {
            return Err("the faces beside it do not close the gap".into());
        }
        let shell = shell_of(&healed, self.cmd)?;
        if shell.faces.len() >= self.shell.faces.len() || shell.is_empty() {
            return Err("the faces beside it do not close the gap".into());
        }
        if let Some(h) = hollow {
            let at = self.hollowed(&healed, &shell, &h)?;
            if let Piece::Hollow(h) = &mut piece {
                h.at = at;
            }
        }
        if !self.leaves(healed, shell, faces) {
            return Err("another face of the body would change with it".into());
        }
        self.taken.push(Taken { piece, faces: faces.to_vec(), stage: self.stages.len() - 1 });
        self.refused.clear();
        Ok(())
    }

    /// `faces` of the source are off it, and `healed` with the faces `shell` is left: nothing is done
    /// where another one is not still there, whole or as part of a larger one.
    fn leaves(&mut self, healed: Body, shell: Shell, faces: &[usize]) -> bool {
        let Some(of) = self.holds(&shell, faces) else { return false };
        self.gone.extend(faces);
        (self.body, self.shell, self.of) = (healed, shell, of);
        true
    }

    /// The source's faces in each of `shell`, where every one but those that are off and `faces` is.
    fn holds(&self, shell: &Shell, faces: &[usize]) -> Option<Vec<Vec<usize>>> {
        let stays: Vec<usize> = (0..self.source.faces.len()).filter(|f| !self.gone.contains(f) && !faces.contains(f)).collect();
        let (of, lost) = shell.holding(self.now(), &stays, &self.tol);
        lost.is_empty().then_some(of)
    }

    /// Takes off what a step of this kind made of the source's `faces`.
    fn undo(&mut self, kind: StepKind, faces: &[usize]) -> std::result::Result<(), String> {
        // These are not off once their faces are.
        if matches!(kind, StepKind::Draft | StepKind::Rib | StepKind::Web) {
            let Found { inside, drafts, .. } = self.candidates();
            let same = |p: &Piece| matches!(p, Piece::Draft(_) | Piece::Ribs(_)) && self.all(&Self::faces_of(p)) == faces;
            if let Some(piece) = inside.into_iter().chain(drafts).flatten().find(same) {
                let own = Self::faces_of(&piece);
                return self.take(piece, &own, faces);
            }
        }
        let own: Vec<usize> = (0..self.of.len()).filter(|f| self.of.get(*f).is_some_and(|of| of.iter().any(|f| faces.contains(f)))).collect();
        let healed = solidcraft_kernel::delete_faces(&self.body, &own).map_err(|e| e.to_string())?;
        let shell = shell_of(&healed, self.cmd)?;
        if self.leaves(healed, shell, faces) { Ok(()) } else { Err("another face of the body would change with it".into()) }
    }

    /// The source's faces as the last draft undone left them.
    fn now(&self) -> &Shell {
        self.stages.last().unwrap_or(self.source)
    }

    /// The body as one straight or turned part, with its faces numbered as the source's.
    fn blank(&self) -> Result<Option<Blank>> {
        let (faces, tol) = (&self.shell.faces, &self.tol);
        let axes = match self.asked.axis {
            Some(axis) => vec![axis],
            None => turned::suggest_axes(faces, tol).into_iter().map(|a| a.axis).collect(),
        };
        for axis in axes {
            let Ok(mut section) = turned::half_section(faces, axis, tol) else { continue };
            if section.unresolved.is_empty() && self.asked.drive.is_empty() {
                for l in &mut section.lands {
                    l.faces = self.all(&l.faces);
                }
                for s in &mut section.shoulders {
                    s.faces = self.all(&s.faces);
                }
                return Ok(Some(Blank::Turned(Box::new(section))));
            }
        }
        let runs = match self.asked.axis {
            Some(axis) => prism::run_along(faces, axis.direction, tol).into_iter().collect(),
            None => prism::suggest_runs(faces, tol),
        };
        for run in runs {
            let read = prism::profile(faces, &|f| self.shell.loops.get(f).cloned().unwrap_or_default(), &run, self.asked.own, None, tol);
            let whole = read.ok().filter(|p| p.unresolved.is_empty()).and_then(|p| p.renumbered(&|f| self.first(f)));
            if let Some(profile) = whole {
                let straight = straight::held(profile, self.asked.drive, *tol, self.asked.name, self.cmd)?;
                return Ok(Some(Blank::Straight(Box::new(straight))));
            }
        }
        Ok(None)
    }

    fn done(self, blank: Blank, stocks: Vec<TimelineStock>) -> Peeled {
        let mut left = Vec::new();
        if matches!(blank, Blank::Base) {
            let mut open: BTreeSet<usize> = (0..self.source.faces.len()).filter(|f| !self.gone.contains(f)).collect();
            for ((_, faces), why) in &self.refused {
                let faces: Vec<usize> = faces.iter().copied().filter(|f| open.remove(f)).collect();
                if !faces.is_empty() {
                    left.push(PlanUnresolved { faces, reason: format!("it could not be taken off: {why}") });
                }
            }
            let other = |f: &usize| !matches!(self.source.faces.get(*f).map(|f| f.shape), Some(Shape::Plane { .. } | Shape::Cylinder { .. }));
            let (odd, plain): (Vec<usize>, Vec<usize>) = open.into_iter().partition(other);
            if !odd.is_empty() {
                left.push(PlanUnresolved { faces: odd, reason: "of a surface no feature here makes".into() });
            }
            if !plain.is_empty() {
                left.push(PlanUnresolved { faces: plain, reason: "what is left is no profile extruded or revolved once".into() });
            }
        }
        Peeled { blank, rest: self.body, stocks, left, taken: self.taken, stages: self.stages }
    }
}

/// `body` without what `steps` made, the last first: what a base feature is.
pub(super) fn without(body: &Body, source: &Shell, steps: &[&PlanStep], tol: Tolerance, cmd: &str) -> Result<Body> {
    let at = |s: &&PlanStep| Some(NeutralChoice { face: *s.faces.first()?, at: s.neutral.as_ref()?.face });
    let choices = TimelineChoices { neutral: Some(steps.iter().filter_map(at).collect()), ..TimelineChoices::default() };
    let asked = Asked { axis: None, drive: &[], choices: &choices, onto: None, own: &Plane::XY, name: "" };
    let mut p = Peel::new(body, source, tol, &asked, cmd);
    for step in steps.iter().rev().filter(|s| !s.faces.is_empty()) {
        cancelled(cmd)?;
        p.undo(step.kind, &step.faces).map_err(|why| bad(cmd, format!("the base feature could not be made without `{}`: {why}", step.id)))?;
    }
    Ok(p.body)
}

/// A flat face whose place along one of the blank's directions is known, and what it follows.
#[derive(Clone)]
struct Level {
    face: usize,
    way: Vec3,
    /// From the blank's corner.
    at: f64,
    /// As the dimensions say it; none where it only stays.
    says: Option<String>,
}

/// A plane to sketch on.
struct Sheet {
    /// As the command takes it.
    plane: Value,
    at: Plane,
}

/// The steps of a plan being written.
pub(super) struct Written {
    pub steps: Vec<PlanStep>,
    pub dimensions: Vec<ProposedDimension>,
    pub measures: BTreeMap<String, PlanMeasure>,
}

struct Writer<'a> {
    /// The faces as they are where the step being written is.
    source: &'a Shell,
    tol: Tolerance,
    body: &'a str,
    choices: &'a TimelineChoices,
    /// The blank's corner, or the middle of its first end, and its directions.
    frame: Frame,
    /// What it turns about, or the line through the middle of its outline.
    middle: Option<Axis>,
    levels: Vec<Level>,
    /// The blank's outer rounds, with the dimension of their diameter.
    rounds: Vec<(usize, String)>,
    /// The walls of a draft that is written, which are square to nothing a step could start on.
    leans: BTreeSet<usize>,
    /// The thickness of each shell by its dimension, with its faces.
    shells: Vec<(String, f64, Vec<usize>)>,
    out: Written,
}

/// The number as a command reads it back: without the noise of its last bits.
fn plain(v: f64) -> f64 {
    let v = (v * 1e9).round() / 1e9;
    if v == 0.0 { 0.0 } else { v }
}

/// How far from what is measured a round value may be: for a fitted body as far as the fit, for an
/// exact one only as far as a file rounds its numbers. A sloping face is another one at once.
pub(super) fn rounding(tol: &Tolerance) -> f64 {
    if tol.angle > EXACT.angle { tol.length } else { 10.0 * EXACT.length }
}

/// The value to use for what is measured: the roundest as near.
pub(super) fn rounded(kind: DimensionKind, measured: f64, tol: &Tolerance) -> f64 {
    // A file's normals are good to about a millionth; a fitted wall is as far off as its corners.
    let near = match (kind.is_angle(), tol.angle > EXACT.angle) {
        (false, _) => rounding(tol),
        (true, false) => 1e-4,
        (true, true) => 2.0 * tol.length,
    };
    turned::nominal(measured, near)
}

/// The steps that put everything back.
pub(super) fn written(source: &Shell, peeled: &Peeled, asked: &Asked<'_>, body: &str, tol: Tolerance) -> Written {
    let out = Written { steps: Vec::new(), dimensions: Vec::new(), measures: BTreeMap::new() };
    let frame = Frame { origin: Vec3::ZERO, ..Frame::on(asked.own) };
    let mut w = Writer {
        source: peeled.stages.last().unwrap_or(source),
        tol,
        body,
        choices: asked.choices,
        frame,
        middle: None,
        levels: Vec::new(),
        rounds: Vec::new(),
        leans: BTreeSet::new(),
        shells: Vec::new(),
        out,
    };
    let taken: BTreeSet<usize> = peeled.taken.iter().flat_map(Taken::removed).copied().collect();
    let rest: Vec<usize> = (0..source.faces.len()).filter(|f| !taken.contains(f)).collect();
    match &peeled.blank {
        Blank::Straight(s) => w.straight(s, rest),
        Blank::Turned(s) => w.turned(s, rest),
        Blank::Kept => w.kept(StepKind::Other, StepStatus::Read, "Existing features", rest),
        Blank::Base => w.kept(StepKind::Base, StepStatus::Base, "Base feature", rest),
    }
    let order = in_order(source, &peeled.taken, asked.choices);
    let copies = w.copies(&order);
    let made = asked.choices.repeats == Some(TimelineRepeats::Pattern);
    for turn in in_turn(source, &order, if made { &copies } else { &[] }) {
        match turn {
            Turn::Piece(k) => {
                let Some(t) = order.get(k) else { continue };
                w.source = peeled.stages.get(t.stage).unwrap_or(source);
                w.piece(t, peeled.stages.get(t.stage + 1));
                // What a pattern or mirror would make the others from says so.
                if !made
                    && copies.iter().any(|c| c.from.first() == Some(&k))
                    && let Some(step) = w.out.steps.last_mut().filter(|s| s.repeats.is_empty())
                {
                    step.repeats = vec![TimelineRepeats::Separate, TimelineRepeats::Pattern];
                }
            }
            Turn::Copies(c) => w.copied(c, &order),
        }
    }
    housing::held_upright(source, &peeled.taken, &mut w.out.measures, &tol);
    w.out
}

/// Pieces that a pattern or mirror makes from others, by their places in the order.
struct Copies {
    from: Vec<usize>,
    /// What it makes, each from the one of `from` at its place, or all from the one.
    to: Vec<usize>,
    by: By,
}

enum By {
    /// In rows from the first, on the plane they are seen on; each row with the faces its spacing
    /// is between.
    Rows(Vec<(Row, Option<[usize; 2]>)>),
    /// So many all round this.
    Ring(Axis, usize),
    /// Across the middle of the blank along this.
    Mirror(Level),
}

/// What is written next.
enum Turn<'a> {
    Piece(usize),
    Copies(&'a Copies),
}

/// Whether `t` starts on, or runs beside, something `on` makes.
fn stands(source: &Shell, t: &Taken, on: &Taken) -> bool {
    let beside = || source.beside(&t.faces).iter().any(|b| on.faces.contains(b));
    let made = |faces: &[usize]| faces.iter().any(|f| on.faces.contains(f));
    match &t.piece {
        // The walls it is made of, before it; and what leans only after it lies on those.
        _ if matches!(on.piece, Piece::Draft(_) | Piece::Hollow(_)) && t.stage <= on.stage && beside() => true,
        Piece::Blend(_) | Piece::Ribs(_) | Piece::Gusset(_) => beside(),
        Piece::Hollow(h) => beside() || made(&h.hollow.outside),
        Piece::Draft(_) => made(&t.faces) || beside(),
        Piece::Holes(h) => h.iter().any(|h| h.mouth.is_some_and(|m| on.faces.contains(&m))),
        Piece::Cut(c) => c.mouth.is_some_and(|m| on.faces.contains(&m)),
        Piece::Boss(b) => on.faces.contains(&b.foot),
    }
}

/// The pieces in their order, and each of `copies` once what it is made from is there, and what
/// it stands on. What stands on a copy follows it.
fn in_turn<'a>(source: &Shell, order: &[&Taken], copies: &'a [Copies]) -> Vec<Turn<'a>> {
    if copies.is_empty() {
        return (0..order.len()).map(Turn::Piece).collect();
    }
    let on = |k: usize| -> Vec<usize> {
        let t = order.get(k);
        (0..order.len()).filter(|&j| j != k && t.zip(order.get(j)).is_some_and(|(t, on)| stands(source, t, on))).collect()
    };
    let on: Vec<Vec<usize>> = (0..order.len()).map(on).collect();
    let mut left: Vec<usize> = (0..order.len()).collect();
    let mut out = Vec::new();
    while !left.is_empty() {
        let ready = |c: &&Copies| {
            let rests = |k: &usize| on.get(*k).is_some_and(|on| on.iter().all(|j| !left.contains(j) || c.to.contains(j)));
            c.to.iter().all(|k| left.contains(k) && rests(k)) && !c.from.iter().any(|k| left.contains(k))
        };
        if let Some(c) = copies.iter().find(ready) {
            left.retain(|k| !c.to.contains(k));
            out.push(Turn::Copies(c));
            continue;
        }
        // The copies still to be made, and all that stands on one.
        let mut waits: BTreeSet<usize> = copies.iter().flat_map(|c| &c.to).copied().filter(|k| left.contains(k)).collect();
        loop {
            let more: Vec<usize> =
                left.iter().copied().filter(|k| !waits.contains(k) && on.get(*k).is_some_and(|on| on.iter().any(|j| waits.contains(j)))).collect();
            if more.is_empty() {
                break;
            }
            waits.extend(more);
        }
        // Where each waits for another, the next goes as it is.
        let at = left.iter().position(|k| !waits.contains(k)).unwrap_or(0);
        out.push(Turn::Piece(left.remove(at)));
    }
    out
}

/// The pieces in the order they are put back: the last off first, but for those asked for before.
fn in_order<'a>(source: &Shell, taken: &'a [Taken], choices: &TimelineChoices) -> Vec<&'a Taken> {
    let mut order: Vec<&Taken> = taken.iter().rev().collect();
    for &f in choices.first.iter().flatten().rev() {
        let Some(at) = order.iter().position(|t| t.faces.contains(&f)) else { continue };
        let t = order.remove(at);
        let after = order.iter().rposition(|on| stands(source, t, on)).map_or(0, |k| k + 1);
        order.insert(after.min(at), t);
    }
    order
}

impl Writer<'_> {
    /// The next name of a sort that no step or dimension has.
    fn next(&self, sort: &str) -> (String, usize) {
        let taken = |id: &str| self.out.steps.iter().any(|s| s.id == id) || self.out.dimensions.iter().any(|d| d.id == id);
        (1..).map(|n| (format!("{sort}_{n}"), n)).find(|(id, _)| !taken(id)).unwrap_or_else(|| (sort.to_owned(), 0))
    }

    /// A dimension of `step` that drives, by the first free name from `id`.
    fn dimension(&mut self, step: &str, id: &str, kind: DimensionKind, measured: f64, faces: Vec<usize>, measure: Option<PlanMeasure>) -> String {
        let taken = |id: &str| self.out.dimensions.iter().any(|d| d.id == id);
        let id = if taken(id) { (2..).map(|n| format!("{id}_{n}")).find(|n| !taken(n)).unwrap_or_default() } else { id.to_owned() };
        self.out.dimensions.push(ProposedDimension {
            id: id.clone(),
            kind,
            measured,
            value: Some(rounded(kind, measured, &self.tol)),
            drives: true,
            instead: None,
            kept: false,
            faces,
            edge: None,
            line: None,
            step: Some(step.to_owned()),
        });
        if let Some(m) = measure {
            self.out.measures.insert(id.clone(), m);
        }
        id
    }

    fn step(&mut self, id: String, label: String, kind: StepKind, commands: Vec<(String, Value)>, faces: Vec<usize>, on: &[usize]) -> PlanStep {
        let makes = |f: &usize| self.out.steps.iter().rev().find(|s| s.faces.contains(f)).map(|s| s.id.clone());
        let mut needs: Vec<String> = on.iter().filter_map(makes).collect();
        needs.sort();
        needs.dedup();
        let dimensions = self.out.dimensions.iter().filter(|d| d.drives && d.step.as_deref() == Some(id.as_str())).map(|d| d.id.clone()).collect();
        let commands = commands.into_iter().map(|(command, params)| PlanCommand { command, params }).collect();
        PlanStep {
            id,
            label,
            kind,
            status: StepStatus::Inferred,
            commands,
            faces,
            dimensions,
            needs,
            end: None,
            ends: Vec::new(),
            out: None,
            directions: Vec::new(),
            repeats: Vec::new(),
            neutral: None,
            neutrals: Vec::new(),
            open: Vec::new(),
        }
    }

    fn level(&self, face: usize) -> Option<Level> {
        self.levels.iter().find(|l| l.face == face && !self.leans.contains(&face)).cloned()
    }

    /// What lies at the origin of the blank's coordinate along `way`: a face, else the place.
    fn zero(&self, way: Vec3) -> PlanPlace {
        let here = |l: &&Level| blank::parallel(l.way, way, self.tol.angle) && l.at.abs() <= self.tol.length;
        self.levels.iter().find(here).map_or(PlanPlace::At(plain(self.frame.zero(way))), |l| PlanPlace::Face(l.face))
    }

    fn straight(&mut self, s: &Straight, faces: Vec<usize>) {
        let p = &s.profile;
        self.frame = Frame::on(&p.frame);
        self.middle = self.frame.middle(p.size());
        let [x, y, d] = self.frame.axes;
        let of = |size: Size| s.rules.dimensions.iter().find(|d| d.size == size && d.drives).map(|_| straight::id_of(p, Some(size)));
        for (face, at, says) in [(p.ends[0], 0.0, None), (p.ends[1], p.depth(), Some("depth".to_owned()))] {
            self.levels.push(Level { face, way: d, at, says });
        }
        let far = p.size();
        for (at, side, axis, own) in p.square_sides(self.tol.length) {
            let (way, whole, size, wall) = if axis == 0 { (x, Measure::Width, far[0], Measure::X) } else { (y, Measure::Height, far[1], Measure::Y) };
            let says = if (own - size).abs() <= self.tol.length {
                s.rules.dimensions.iter().find(|d| d.size.what == whole && d.drives).map(|d| straight::id_of(p, Some(d.size)))
            } else {
                of(Size { what: wall, on: at })
            };
            for &face in &side.faces {
                self.levels.push(Level { face, way, at: own, says: says.clone().filter(|_| own.abs() > self.tol.length) });
            }
        }
        for mut d in s.dimensions() {
            d.step = Some("stock".into());
            let size = s.rules.dimensions.iter().map(|r| r.size).find(|r| straight::id_of(p, Some(*r)) == d.id);
            let along = xyz(self.frame.axes[2]);
            let depth = || PlanMeasure::Between { from: PlanPlace::Face(p.ends[0]), to: PlanPlace::Face(p.ends[1]), along };
            let measure = size.map_or_else(|| Some(depth()), |size| measure_of(p, size, x, y));
            if let Some(m) = measure.filter(|_| d.drives) {
                self.out.measures.insert(d.id.clone(), m);
            }
            self.out.dimensions.push(d);
        }
        let mut commands = vec![create("Profile", &json!({"origin": xyz(p.frame.origin), "x_dir": xyz(x), "y_dir": xyz(y)}))];
        let names = Names { sketch: "Profile".into(), parameters: BTreeMap::new(), others: BTreeMap::new() };
        commands.extend(s.commands(&names, Some(self.body)));
        let step = self.step("stock".into(), "Stock".into(), StepKind::Stock, commands, faces, &[]);
        self.out.steps.push(step);
    }

    fn turned(&mut self, s: &HalfSection, faces: Vec<usize>) {
        let Some(plane) = s.plane() else { return };
        self.frame = Frame::about(&plane);
        let [x, _, d] = self.frame.axes;
        self.middle = Axis::new(plane.origin, d);
        let all = dimensions(s, self.tol.length);
        let of = |faces: &Vec<usize>| all.iter().find(|d| d.faces == *faces).map(|d| (d.id.clone(), d.measured));
        for shoulder in &s.shoulders {
            let known = of(&shoulder.faces);
            for &face in &shoulder.faces {
                let at = known.as_ref().map_or(0.0, |(_, at)| *at);
                self.levels.push(Level { face, way: d, at, says: known.as_ref().map(|(id, _)| id.clone()) });
            }
        }
        for land in s.lands.iter().filter(|l| l.outward) {
            if let Some((id, _)) = of(&land.faces) {
                self.rounds.extend(land.faces.iter().map(|f| (*f, id.clone())));
            }
        }
        let end = self.zero(d);
        for mut one in all {
            one.step = Some("stock".into());
            if let Some(&face) = one.faces.first() {
                let round = matches!(one.kind, DimensionKind::Diameter | DimensionKind::Bore);
                let from = end;
                let measure =
                    if round { PlanMeasure::Diameter(face) } else { PlanMeasure::Between { from, to: PlanPlace::Face(face), along: xyz(d) } };
                self.out.measures.insert(one.id.clone(), measure);
            }
            self.out.dimensions.push(one);
        }
        let mut commands = vec![create("Section", &json!({"origin": xyz(plane.origin), "x_dir": xyz(x), "y_dir": xyz(d)}))];
        let names = Names { sketch: "Section".into(), parameters: BTreeMap::new(), others: BTreeMap::new() };
        commands.extend(turned_commands(s, &self.out.dimensions, &names, Some(self.body)));
        let step = self.step("stock".into(), "Stock".into(), StepKind::Stock, commands, faces, &[]);
        self.out.steps.push(step);
    }

    /// What is kept without features of its own here: only where its faces are is known.
    fn kept(&mut self, kind: StepKind, status: StepStatus, label: &str, faces: Vec<usize>) {
        let rim: Vec<Vec3> = faces.iter().filter_map(|&f| self.source.faces.get(f)).flat_map(|f| f.rim.iter().copied()).collect();
        self.frame = self.frame.from_low(&rim);
        for &face in &faces {
            let Some(Shape::Plane { point, normal }) = self.source.faces.get(face).map(|f| f.shape) else { continue };
            if let Some(way) = self.frame.square_to(normal) {
                self.levels.push(Level { face, way, at: self.frame.along(point, way), says: None });
            }
        }
        let id = if kind == StepKind::Base { "base" } else { "existing" };
        let step = self.step(id.into(), label.into(), kind, Vec::new(), faces, &[]);
        self.out.steps.push(PlanStep { status, ..step });
    }

    /// The plane `at` from the blank's origin along `way`, seen from `out`, one way or the other
    /// along it.
    fn sheet(&self, out: Vec3, way: Vec3, at: f64, says: Option<&str>) -> Sheet {
        let on = self.frame.sheet(out, way, at, self.tol.angle);
        let origin = match says {
            None => json!(xyz(on.origin).map(plain)),
            Some(says) => self.spot(&[(way, says)]),
        };
        Sheet { plane: json!({"origin": origin, "x_dir": xyz(on.x).map(plain), "y_dir": xyz(on.y).map(plain)}), at: on }
    }

    /// The place as far from the blank's origin each way as the text with it says.
    fn spot(&self, ways: &[(Vec3, &str)]) -> Value {
        let from = xyz(self.frame.origin);
        let one = |axis: usize| {
            let start = plain(from.get(axis).copied().unwrap_or_default());
            let mut text = String::new();
            for (way, says) in ways {
                let w = plain(xyz(*way).get(axis).copied().unwrap_or_default());
                let term = match (w.abs() == 1.0, says.contains(' ')) {
                    (true, false) => (*says).to_owned(),
                    (true, true) => format!("({says})"),
                    (false, _) => format!("({says}) * {}", w.abs()),
                };
                match () {
                    () if w == 0.0 => {}
                    () if text.is_empty() && start == 0.0 && w > 0.0 => text = term,
                    () if text.is_empty() => text = format!("{start} mm {} {term}", if w > 0.0 { '+' } else { '-' }),
                    () => text = format!("{text} {} {term}", if w > 0.0 { '+' } else { '-' }),
                }
            }
            if text.is_empty() { json!(start) } else { json!(text) }
        };
        json!([one(0), one(1), one(2)])
    }

    /// How far an outline or point is from a sketch's axis: nothing where it is on it, and what
    /// says so, a dimension of its own where nothing else does.
    fn away(&mut self, step: &str, id: &str, kind: DimensionKind, at: f64, way: Vec3, to: PlanPlace, faces: &[usize]) -> Option<String> {
        if at.abs() <= self.tol.length {
            return None;
        }
        let from = self.zero(way);
        // The same place as another of the step's.
        let same = |d: &&ProposedDimension| d.kind == kind && d.step.as_deref() == Some(step) && (d.measured - at.abs()).abs() <= self.tol.length;
        let along = if at < 0.0 { way * -1.0 } else { way };
        if let Some(d) = self.out.dimensions.iter().find(same)
            && let Some(PlanMeasure::Between { along: a, .. }) = self.out.measures.get(&d.id)
            && blank::sense(Vec3::from(*a), along) > 0.0
        {
            return Some(d.id.clone());
        }
        let from = if let (PlanPlace::At(v), true) = (from, at < 0.0) { PlanPlace::At(-v) } else { from };
        Some(self.dimension(step, id, kind, at.abs(), faces.to_vec(), Some(PlanMeasure::Between { from, to, along: xyz(along) })))
    }

    fn end(&self, faces: &[usize], own: TimelineEnd) -> TimelineEnd {
        self.choices.ends.iter().flatten().find(|e| faces.contains(&e.face)).map_or(own, |e| e.end)
    }

    /// A cut from the side `cut` is seen from; `first` has the others too.
    fn cut(&mut self, cut: &Cut, first: &Cut, faces: &[usize]) {
        let (kind, sort, title) = match (cut.floor, cut.open.is_empty()) {
            (None, _) => (StepKind::Opening, "opening", "Opening"),
            (_, true) => (StepKind::Pocket, "pocket", "Pocket"),
            _ => (StepKind::Step, "step", "Step"),
        };
        let (id, n) = self.next(sort);
        let label = format!("{title} {n}");
        let out = cut.normal;
        let zero = self.frame.zero(out);
        let from_origin = |at: f64| at - zero;
        let mouth = cut.mouth.and_then(|m| self.level(m));
        let mut runs_out = false;
        let mut start = Level { face: usize::MAX, way: out, at: from_origin(cut.at[1]), says: None };
        if let Some(l) = mouth {
            start = l;
        } else if let (None, Some(floor)) = (cut.mouth, cut.floor) {
            // It starts on no flat face: from the floor out, then.
            runs_out = true;
            let at = from_origin(cut.at[0]);
            let says = self.away(&id, &format!("{id}_level"), DimensionKind::CutLevel, at, out, PlanPlace::Face(floor), &[floor]);
            start = Level { face: floor, way: if at < 0.0 { out * -1.0 } else { out }, at: at.abs(), says };
        }
        let sheet = self.sheet(out, start.way, start.at, start.says.as_deref());
        let Some(profile) = cut.profile(self.source, &sheet.at, &self.tol) else { return };
        let Some(drawn) = self.outline(&id, profile, &sheet, &cut.open, [DimensionKind::CutX, DimensionKind::CutY], faces) else { return };
        let own = if runs_out || (cut.floor.is_none() && !cut.beyond) { TimelineEnd::ThroughAll } else { TimelineEnd::Distance };
        let end = self.end(faces, own);
        let bottom = cut.floor.or(cut.far);
        let mut extrude = json!({"name": label, "sketch": format!("{label} profile"), "operation": "cut", "targets": [self.body]});
        if !runs_out {
            extrude["direction"] = json!("negative");
        }
        if end == TimelineEnd::ThroughAll {
            extrude["through_all"] = json!(true);
        } else {
            let place = |f: Option<usize>, at: f64| f.map_or(PlanPlace::At(plain(at)), PlanPlace::Face);
            let measure = PlanMeasure::Between { from: place(bottom, cut.at[0]), to: place(cut.mouth, cut.at[1]), along: xyz(out) };
            let own = self.dimension(
                &id,
                &format!("{id}_depth"),
                DimensionKind::CutDepth,
                cut.at[1] - cut.at[0],
                bottom.into_iter().collect(),
                Some(measure),
            );
            extrude["distance"] = json!(own);
            if let Some(floor) = cut.floor.filter(|_| !runs_out) {
                // In from where it starts, whichever way that is counted.
                let at = from_origin(cut.at[0]) * blank::sense(out, start.way);
                let sign = if blank::sense(out, start.way) > 0.0 { '-' } else { '+' };
                let says = start.says.as_ref().map_or_else(|| format!("{} mm {sign} {own}", plain(start.at)), |s| format!("{s} {sign} {own}"));
                self.levels.push(Level { face: floor, way: start.way, at, says: Some(says) });
            }
        }
        if runs_out && let Some(floor) = cut.floor {
            self.levels.push(Level { face: floor, ..start.clone() });
        }
        let mut commands = vec![create(&format!("{label} profile"), &sheet.plane)];
        commands.extend(drawn);
        commands.push(("solid.extrude".into(), extrude));
        let sides = || std::iter::once(first).chain(&first.or).map(|c| c.normal).filter(|n| !blank::one_way(*n, out, self.tol.angle));
        let directions = sides().map(|n| xyz(n).map(plain)).collect();
        let step = self.step(id, label, kind, commands, faces.to_vec(), &cut.mouth.into_iter().collect::<Vec<_>>());
        let ends = if cut.floor.is_none() && !cut.beyond { vec![TimelineEnd::ThroughAll, TimelineEnd::Distance] } else { Vec::new() };
        self.out.steps.push(PlanStep { end: Some(end), ends, out: Some(xyz(out).map(plain)), directions, ..step });
    }

    /// The commands that draw `profile` on `sheet`, with the dimensions that hold it: its own, but
    /// where it is open, beside one of `open_at`, those of what it runs out to.
    fn outline(
        &mut self,
        id: &str,
        profile: Profile,
        sheet: &Sheet,
        open_at: &[usize],
        kinds: [DimensionKind; 2],
        faces: &[usize],
    ) -> Option<Vec<(String, Value)>> {
        let corner = profile.corner();
        let profile = profile.shifted(corner * -1.0);
        let rules = profile.rules(&[], &self.tol)?;
        let ways = [sheet.at.x, sheet.at.y];
        let mut place = Place { corner, from: [None, None] };
        let sizes = [(corner.x, "x", kinds[0]), (corner.y, "y", kinds[1])];
        for (axis, (at, own, kind)) in sizes.into_iter().enumerate() {
            let Some(&way) = ways.get(axis) else { continue };
            let to = low_side(&profile, axis);
            // Open at that side, it goes on as far as the body does.
            let open =
                to.1.and_then(|f| open_at.contains(&f).then(|| self.level(f)).flatten())
                    .and_then(|l| l.says.filter(|_| blank::sense(l.way, way) > 0.0));
            let says = if open.is_some() { open } else { self.away(id, &format!("{id}_{own}"), kind, at, way, to.0, faces) };
            if let Some(from) = place.from.get_mut(axis) {
                *from = says;
            }
        }
        let mut says: Vec<(Size, String)> = Vec::new();
        for d in rules.dimensions.iter().filter(|d| d.drives) {
            let side = profile.side(d.size.on);
            let open = side.and_then(|s| s.faces.iter().copied().find(|f| open_at.contains(f)));
            let axis = usize::from(d.size.what == Measure::Height);
            let known = match d.size.what {
                Measure::Width | Measure::Height => open.and_then(|f| self.level(f)).and_then(|l| {
                    let whole = l.says.filter(|_| ways.get(axis).is_some_and(|w| blank::sense(l.way, *w) > 0.0))?;
                    let c = if axis == 0 { corner.x } else { corner.y };
                    match place.from.get(axis)? {
                        None => Some(whole),
                        Some(own) if c > 0.0 => Some(format!("{whole} - {own}")),
                        Some(_) => None,
                    }
                }),
                Measure::Radius | Measure::Diameter => open
                    .and_then(|f| self.rounds.iter().find(|(r, _)| *r == f))
                    .map(|(_, id)| if d.size.what == Measure::Radius { format!("{id} / 2") } else { id.clone() }),
                _ => None,
            };
            let name = known.unwrap_or_else(|| {
                let own = format!("{id}_{}", straight::id_of(&profile, Some(d.size)));
                let faces = side.map(|s| s.faces.clone()).unwrap_or_default();
                let measure = measure_of(&profile, d.size, sheet.at.x, sheet.at.y);
                self.dimension(id, &own, straight::kind_of(&profile, Some(d.size)), d.measured, faces, measure)
            });
            says.push((d.size, name));
        }
        let held = |d: &cad_geom::prism_rules::Dimension| says.iter().find(|(s, _)| *s == d.size).map(|(_, n)| Held::By(n.clone()));
        let mut commands = straight::drawing(&profile.squared(&self.tol), &rules, &place, &held);
        commands.push(("sketch.finish".into(), json!({})));
        Some(commands)
    }

    /// What stands on a face, added to it.
    fn boss(&mut self, boss: &Boss, faces: &[usize]) {
        let (id, n) = self.next("boss");
        let label = format!("Boss {n}");
        let out = boss.normal;
        let start = self.level(boss.foot).unwrap_or_else(|| Level { face: boss.foot, way: out, at: boss.at[0] - self.frame.zero(out), says: None });
        let sheet = self.sheet(out, start.way, start.at, start.says.as_deref());
        let Some(profile) = boss.profile(self.source, &sheet.at, &self.tol) else { return };
        let Some(drawn) = self.outline(&id, profile, &sheet, &[], [DimensionKind::BossX, DimensionKind::BossY], faces) else { return };
        let high = boss.at[1] - boss.at[0];
        let measure = PlanMeasure::Between { from: PlanPlace::Face(boss.foot), to: PlanPlace::Face(boss.top), along: xyz(out) };
        let own = self.dimension(&id, &format!("{id}_rise"), DimensionKind::BossHeight, high, vec![boss.top], Some(measure));
        let up = blank::sense(out, start.way);
        let sign = if up > 0.0 { '+' } else { '-' };
        let says = start.says.as_ref().map_or_else(|| format!("{} mm {sign} {own}", plain(start.at)), |s| format!("{s} {sign} {own}"));
        self.levels.push(Level { face: boss.top, way: start.way, at: start.at + high * up, says: Some(says) });
        let mut commands = vec![create(&format!("{label} profile"), &sheet.plane)];
        commands.extend(drawn);
        let extrude = json!({"name": label, "sketch": format!("{label} profile"), "operation": "join", "distance": own, "targets": [self.body]});
        commands.push(("solid.extrude".into(), extrude));
        let step = self.step(id, label, StepKind::Boss, commands, faces.to_vec(), &[boss.foot]);
        self.out.steps.push(PlanStep { out: Some(xyz(out).map(plain)), ..step });
    }

    fn holes(&mut self, holes: &[Hole], faces: &[usize]) {
        let Some(h) = holes.first() else { return };
        let (id, n) = self.next("hole");
        let label = format!("Hole {n}");
        let out = h.axis.direction * -1.0;
        // On a round face it starts where that is highest over the hole, and is as deep as from
        // where its axis meets the face.
        let wide = h.opening() / 2.0;
        let crest = |f: usize| blank::crest(&self.frame, &self.source.shape(f), &h.axis, wide, out, self.tol.angle).map(|c| (f, c));
        let round = self.source.beside(&h.faces).into_iter().find_map(crest).filter(|_| h.mouth.is_none());
        let begins = self.frame.along(h.axis.origin, out);
        let over = round.map_or(0.0, |(_, c)| c.enters - begins);
        let start = h.mouth.and_then(|m| self.level(m)).unwrap_or_else(|| {
            let known = round.filter(|(_, c)| c.axis.is_some_and(|a| a.abs() <= self.tol.length));
            let says = known.and_then(|(f, _)| self.rounds.iter().find(|(r, _)| *r == f)).map(|(_, d)| format!("{d} / 2"));
            Level { face: usize::MAX, way: out, at: round.map_or(begins, |(_, c)| c.at), says }
        });
        let sheet = self.sheet(out, start.way, start.at, start.says.as_deref());
        let diameter = self.dimension(&id, &id, DimensionKind::Bore, h.diameter, bores(holes), Some(PlanMeasure::Diameter(h.bore)));
        let mut commands = vec![create(&format!("{label} places"), &sheet.plane)];
        let mut points = Vec::new();
        let repeat = self.repeat(holes, &sheet.at);
        let pattern = repeat.as_ref().filter(|_| self.choices.repeats == Some(TimelineRepeats::Pattern));
        // Of a pattern only the first is placed.
        let first = pattern.map(Repeat::first);
        for h in holes.iter().enumerate().filter(|(k, _)| first.is_none_or(|f| f == *k)).map(|(_, h)| h) {
            let at = sheet.at.to_local(h.axis.origin);
            let p = format!("place_{}", points.len() + 1);
            commands.push(("sketch.point".into(), json!({"point": [at.x, at.y], "id": p, "connect": false})));
            for (at, way, axis, own, kind) in [(at.x, sheet.at.x, "y", "x", DimensionKind::HoleX), (at.y, sheet.at.y, "x", "y", DimensionKind::HoleY)]
            {
                let says = self.away(&id, &format!("{id}_{own}"), kind, at, way, PlanPlace::Face(h.bore), &[h.bore]);
                commands.push(match says {
                    Some(value) => ("sketch.dimension".into(), json!({"entities": [axis, p], "value": value})),
                    None => ("sketch.constraint.coincident".into(), json!({"a": p, "b": axis})),
                });
            }
            points.push(p);
        }
        commands.push(("sketch.finish".into(), json!({})));
        let mut hole = json!({"name": label, "sketch": format!("{label} places"), "points": points, "diameter": diameter, "targets": [self.body]});
        let deg = |a: f64| format!("{} deg", turned::nominal(a.to_degrees(), 1e-4));
        if let Some(tip) = h.tip {
            hole["type"] = json!("drilled");
            hole["tip_angle"] = json!(deg(tip));
        }
        let seat = |w: &mut Self, s: &Seat, far: bool| {
            let own = |what: &str| if far { format!("{id}_far_{what}") } else { format!("{id}_{what}") };
            match *s {
                Seat::Bore { diameter, depth, faces: [wall, floor] } => {
                    let wide =
                        w.dimension(&id, &own("counterbore"), DimensionKind::SeatDiameter, diameter, vec![wall], Some(PlanMeasure::Diameter(wall)));
                    let mouth = h.mouth.filter(|_| !far);
                    let measure = mouth.map(|m| PlanMeasure::Between { from: PlanPlace::Face(floor), to: PlanPlace::Face(m), along: xyz(out) });
                    let deep = w.dimension(
                        &id,
                        &own("counterbore_depth"),
                        DimensionKind::SeatDepth,
                        if far { depth } else { depth + over },
                        vec![floor],
                        measure,
                    );
                    json!({"type": "counterbore", "cb_diameter": wide, "cb_depth": deep})
                }
                Seat::Sink { diameter, angle, face } => {
                    let wide = w.dimension(&id, &own("countersink"), DimensionKind::SeatDiameter, diameter, vec![face], None);
                    json!({"type": "countersink", "cs_diameter": wide, "cs_angle": deg(angle)})
                }
            }
        };
        if let Some(s) = &h.seat
            && let Value::Object(with) = seat(self, s, false)
        {
            with.into_iter().for_each(|(k, v)| hole[k] = v);
        }
        if let Some(s) = &h.far {
            hole["far"] = seat(self, s, true);
        }
        let through = h.through && !h.beyond;
        let end = self.end(faces, if through { TimelineEnd::ThroughAll } else { TimelineEnd::Distance });
        if end == TimelineEnd::Distance {
            let floor = h.floor.zip(h.mouth);
            let measure = floor.map(|(f, m)| PlanMeasure::Between { from: PlanPlace::Face(f), to: PlanPlace::Face(m), along: xyz(out) });
            hole["depth"] =
                json!(self.dimension(&id, &format!("{id}_depth"), DimensionKind::HoleDepth, h.depth + over, h.floor.into_iter().collect(), measure));
        }
        commands.push(("solid.hole".into(), hole));
        if let Some(repeat) = pattern {
            commands.push(self.pattern(&id, &label, holes, repeat, &sheet.at));
        }
        let step = self.step(id, label, StepKind::Hole, commands, faces.to_vec(), &h.mouth.into_iter().collect::<Vec<_>>());
        let ends = if through { vec![TimelineEnd::ThroughAll, TimelineEnd::Distance] } else { Vec::new() };
        let repeats = match (&repeat, pattern) {
            (None, _) => Vec::new(),
            (Some(_), None) => vec![TimelineRepeats::Separate, TimelineRepeats::Pattern],
            (Some(_), Some(_)) => vec![TimelineRepeats::Pattern, TimelineRepeats::Separate],
        };
        self.out.steps.push(PlanStep { end: Some(end), ends, out: Some(xyz(out).map(plain)), repeats, ..step });
    }

    /// How `holes` repeat on the sheet `at`: in rows, or all round a circle. Four in a square are
    /// both: a circle on a part that is turned.
    fn repeat(&self, holes: &[Hole], at: &Plane) -> Option<Repeat> {
        let on = |h: &Hole| at.to_local(h.axis.origin);
        let points: Vec<Vec2> = holes.iter().map(on).collect();
        let rows = || repeats::in_rows(&points, at, self.tol.length).map(Repeat::Rows);
        let ring = || hole_ring(&points, self.tol.length).map(Repeat::Ring);
        if self.rounds.is_empty() { rows().or_else(ring) } else { ring().or_else(rows) }
    }

    /// The command that repeats the first of `holes`.
    fn pattern(&mut self, id: &str, label: &str, holes: &[Hole], repeat: &Repeat, at: &Plane) -> (String, Value) {
        match repeat {
            Repeat::Rows(rows) => {
                let bore = |k: usize| holes.get(k).map(|h| h.bore);
                let rows: Vec<_> = rows.rows.iter().map(|r| (*r, bore(rows.first).zip(bore(r.next)).map(<[usize; 2]>::from))).collect();
                self.rows(id, &format!("{label} pattern"), &[label.to_owned()], &rows, &bores(holes))
            }
            Repeat::Ring(ring) => {
                let centre = at.to_world(ring.centre);
                let axis = json!({"origin": xyz(centre).map(plain), "dir": xyz(at.normal()).map(plain)});
                let params = json!({"name": format!("{label} pattern"), "features": [label], "axis": axis, "count": holes.len()});
                ("solid.pattern.circular".into(), params)
            }
        }
    }

    /// The command that repeats `features` in rows, each with a spacing of its own.
    fn rows(&mut self, id: &str, name: &str, features: &[String], rows: &[(Row, Option<[usize; 2]>)], faces: &[usize]) -> (String, Value) {
        let mut params = json!({"name": name, "features": features});
        for (k, (row, between)) in rows.iter().enumerate() {
            let along = xyz(row.way);
            let measure = between.map(|[a, b]| PlanMeasure::Between { from: PlanPlace::Face(a), to: PlanPlace::Face(b), along });
            let own = self.dimension(id, &format!("{id}_spacing"), DimensionKind::Spacing, row.spacing, faces.to_vec(), measure);
            params[format!("dir{}", k + 1)] = json!(along.map(plain));
            params[format!("count{}", k + 1)] = json!(row.count);
            params[format!("spacing{}", k + 1)] = json!(own);
        }
        ("solid.pattern.rectangular".into(), params)
    }

    /// How close the faces of two alike pieces are.
    fn near(&self) -> f64 {
        4.0 * self.tol.length + 0.02
    }

    /// The blank's far side along `way`, if its near one is where its measures start.
    fn across(&self, way: Vec3) -> Option<Level> {
        let along = |l: &&Level| blank::one_way(l.way, way, self.tol.angle);
        let far = self.levels.iter().filter(along).max_by(|a, b| a.at.total_cmp(&b.at))?;
        (far.at > self.tol.length).then(|| far.clone())
    }

    /// What patterns and mirrors could make from others of `order`: alike ones all round what the
    /// blank turns about or in rows, then those on both sides of its middle.
    fn copies(&self, order: &[&Taken]) -> Vec<Copies> {
        let sort = |t: &Taken| match &t.piece {
            Piece::Blend(_) | Piece::Ribs(_) | Piece::Gusset(_) | Piece::Hollow(_) | Piece::Draft(_) => None,
            Piece::Cut(c) => Some((c.floor.is_some(), c.open.len())),
            Piece::Boss(_) => Some((true, usize::MAX)),
            Piece::Holes(h) => (h.len() == 1).then_some((false, usize::MAX)),
        };
        let seen = |t: &Taken| match &t.piece {
            Piece::Cut(c) => Some(c.normal),
            Piece::Boss(b) => Some(b.normal),
            Piece::Holes(h) => h.first().map(|h| h.axis.direction * -1.0),
            _ => None,
        };
        let faces = |of: &[usize]| -> Vec<&[usize]> { of.iter().filter_map(|k| order.get(*k)).map(|t| t.faces.as_slice()).collect() };
        let near = self.near();
        let turned = !self.rounds.is_empty();
        let mut out: Vec<Copies> = Vec::new();
        let mut left: Vec<usize> = (0..order.len()).filter(|k| order.get(*k).is_some_and(|t| seen(t).is_some())).collect();
        if left.len() > repeats::MAX_PIECES {
            return out;
        }
        let mut at = 0;
        while let Some(&k) = left.get(at) {
            at += 1;
            let Some(own) = order.get(k) else { continue };
            let Some(kind) = sort(own) else { continue };
            let alike: Vec<usize> =
                left.iter().copied().filter(|j| *j == k || (*j > k && order.get(*j).is_some_and(|t| sort(t) == Some(kind)))).collect();
            let all = faces(&alike);
            let ring = || {
                let axis = self.middle?;
                let round = repeats::all_round(self.source, &all, &axis, near).filter(|r| turned || r.len() > 2)?;
                Some((round.clone(), By::Ring(axis, round.len())))
            };
            let rows = || {
                let sheet = self.frame.sheet(seen(own)?, self.frame.axes[2], 0.0, self.tol.angle);
                let found: Rows = repeats::in_rows_of(self.source, &all, &sheet, near)?;
                let first = all.get(found.first)?;
                let one = |r: &Row| (*r, all.get(r.next).and_then(|to| repeats::apart(self.source, first, to, r, near)));
                let others = (0..all.len()).filter(|i| *i != found.first);
                Some((std::iter::once(found.first).chain(others).collect(), By::Rows(found.rows.iter().map(one).collect())))
            };
            let found: Option<(Vec<usize>, By)> = if turned { ring().or_else(rows) } else { rows().or_else(ring) };
            let Some((members, by)) = found else { continue };
            let members: Vec<usize> = members.iter().filter_map(|i| alike.get(*i)).copied().collect();
            left.retain(|k| !members.contains(k));
            at = 0;
            let (from, to) = members.split_at(1.min(members.len()));
            out.push(Copies { from: from.to_vec(), to: to.to_vec(), by });
        }
        // On each side of the middle the most of them are on both sides of.
        let sides = self.frame.axes.into_iter().filter_map(|way| {
            let far = self.across(way)?;
            let pairs = repeats::mirrored(self.source, &faces(&left), &self.frame.halfway(way, far.at)?, near);
            Some((pairs, far))
        });
        let most = sides
            .fold(None, |most: Option<(Vec<[usize; 2]>, Level)>, s| if most.as_ref().is_none_or(|m| s.0.len() > m.0.len()) { Some(s) } else { most });
        if let Some((pairs, far)) = most.filter(|(p, _)| !p.is_empty()) {
            let (from, to) = pairs.iter().filter_map(|[a, b]| Some((*left.get(*a)?, *left.get(*b)?))).unzip();
            out.push(Copies { from, to, by: By::Mirror(far) });
        }
        out
    }

    /// The step that makes some pieces from others.
    fn copied(&mut self, c: &Copies, order: &[&Taken]) {
        let faces = |of: &[usize]| -> Vec<usize> { of.iter().filter_map(|k| order.get(*k)).flat_map(|t| t.faces.iter().copied()).collect() };
        let (from, mut to) = (faces(&c.from), faces(&c.to));
        to.sort_unstable();
        // By the features' names, which are the steps' labels.
        let made: Vec<String> = self.out.steps.iter().filter(|s| s.faces.iter().any(|f| from.contains(f))).map(|s| s.label.clone()).collect();
        let (sort, title, kind) = match c.by {
            By::Mirror(_) => ("mirror", "Mirror", StepKind::Mirror),
            _ => ("pattern", "Pattern", StepKind::Pattern),
        };
        let (id, n) = self.next(sort);
        let label = format!("{title} {n}");
        let command = match &c.by {
            By::Rows(rows) => self.rows(&id, &label, &made, rows, &to),
            By::Ring(axis, count) => {
                let [x, y, d] = self.frame.axes;
                let half = |way: Vec3| self.across(way).and_then(|l| l.says).map(|s| half(&s));
                // About the middle of a straight blank, wherever that comes to be.
                let origin = match (half(x), half(y)) {
                    (Some(a), Some(b)) if self.rounds.is_empty() => self.spot(&[(x, &a), (y, &b)]),
                    _ => json!(xyz(axis.origin).map(plain)),
                };
                let axis = json!({"origin": origin, "dir": xyz(d).map(plain)});
                ("solid.pattern.circular".into(), json!({"name": label, "features": made, "axis": axis, "count": count}))
            }
            By::Mirror(far) => {
                let says = far.says.as_deref().map(half);
                let plane = self.sheet(far.way, far.way, far.at / 2.0, says.as_deref()).plane;
                ("solid.mirror".into(), json!({"name": label, "features": made, "plane": plane}))
            }
        };
        let step = self.step(id, label, kind, vec![command], to, &from);
        self.out.steps.push(PlanStep { repeats: vec![TimelineRepeats::Pattern, TimelineRepeats::Separate], ..step });
    }

    /// One piece put back; `straight` is the body before the draft it is, if it is one.
    fn piece(&mut self, t: &Taken, straight: Option<&Shell>) {
        match &t.piece {
            Piece::Ribs(r) => self.ribs(r, &t.faces),
            Piece::Gusset(g) => self.gusset(g, &t.faces),
            Piece::Hollow(h) => self.shell(h, &t.faces),
            Piece::Draft(d) => self.draft(d, straight.unwrap_or(self.source), &t.faces),
            Piece::Blend(b) => self.blend(b, &t.faces),
            Piece::Holes(h) => self.holes(h, &t.faces),
            Piece::Cut(c) => {
                let out = self.choices.directions.iter().flatten().find(|d| t.faces.contains(&d.face)).map(|d| Vec3::from(d.out));
                let other = out.and_then(|o| c.or.iter().find(|c| blank::is_given(c.normal, o)));
                self.cut(other.unwrap_or(c), c, &t.faces);
            }
            Piece::Boss(b) => self.boss(b, &t.faces),
        }
    }

    fn blend(&mut self, b: &Blend, faces: &[usize]) {
        let edges: Vec<[f64; 3]> = b.edges.iter().map(|p| xyz(*p).map(plain)).collect();
        let [bevel, on, other] = b.sample;
        let (id, label, kind, command) = match b.size {
            BlendSize::Radius(r) => {
                let (id, n) = self.next("fillet");
                let label = format!("Fillet {n}");
                let radius = self.dimension(&id, &id, DimensionKind::Fillet, r, faces.to_vec(), Some(PlanMeasure::Radius(bevel)));
                let params = json!({"name": label, "edges": edges, "radius": radius, "body": self.body});
                (id, label, StepKind::Fillet, ("solid.fillet", params))
            }
            BlendSize::Setbacks([first, second]) => {
                let (id, n) = self.next("chamfer");
                let label = format!("Chamfer {n}");
                let set = |on: usize, other: usize| Some(PlanMeasure::Setback { bevel, on, other });
                let own = self.dimension(&id, &id, DimensionKind::Chamfer, first, faces.to_vec(), set(on, other));
                let mut params = json!({"name": label, "edges": edges, "distance": own, "body": self.body});
                if (first - second).abs() > self.tol.length {
                    let own = self.dimension(&id, &format!("{id}_other"), DimensionKind::Chamfer, second, faces.to_vec(), set(other, on));
                    params["distance2"] = json!(own);
                }
                (id, label, StepKind::Chamfer, ("solid.chamfer", params))
            }
        };
        let beside = self.source.beside(faces);
        let step = self.step(id, label, kind, vec![(command.0.to_owned(), command.1)], faces.to_vec(), &beside);
        self.out.steps.push(step);
    }
}

/// Alike holes that one placed and a pattern make.
enum Repeat {
    Rows(Rows),
    Ring(HoleRing),
}

impl Repeat {
    /// Which of the holes is the one placed.
    fn first(&self) -> usize {
        match self {
            Repeat::Rows(rows) => rows.first,
            Repeat::Ring(ring) => ring.order.first().copied().unwrap_or(0),
        }
    }
}

/// Half of what `says` comes to.
fn half(says: &str) -> String {
    if says.contains(' ') { format!("({says}) / 2") } else { format!("{says} / 2") }
}

fn bores(holes: &[Hole]) -> Vec<usize> {
    holes.iter().map(|h| h.bore).collect()
}

fn create(name: &str, plane: &Value) -> (String, Value) {
    ("sketch.create".into(), json!({"name": name, "plane": plane, "project_edges": false}))
}

/// The side an outline ends on at its left (0) or below (1), as a place, and its face.
fn low_side(p: &Profile, axis: usize) -> (PlanPlace, Option<usize>) {
    match p.lowest(axis) {
        Some(Lowest::Wall(f)) => (PlanPlace::Face(f), Some(f)),
        Some(Lowest::Round(f)) => (PlanPlace::Before(f), Some(f)),
        None => (PlanPlace::At(0.0), None),
    }
}

/// What a dimension of an outline measures on the body, with the outline's x and y there.
fn measure_of(p: &Profile, size: Size, x: Vec3, y: Vec3) -> Option<PlanMeasure> {
    let side = p.side(size.on)?;
    let face = *side.faces.first()?;
    let round = side.curve.round().is_some();
    let between = |axis: usize, to: PlanPlace| {
        let (from, known) = low_side(p, axis);
        known.map(|_| PlanMeasure::Between { from, to, along: xyz(if axis == 0 { x } else { y }) })
    };
    let far = if round { PlanPlace::Past(face) } else { PlanPlace::Face(face) };
    match size.what {
        Measure::Radius => Some(PlanMeasure::Radius(face)),
        Measure::Diameter => Some(PlanMeasure::Diameter(face)),
        Measure::Width => between(0, far),
        Measure::Height => between(1, far),
        Measure::X => between(0, PlanPlace::Face(face)),
        Measure::Y => between(1, PlanPlace::Face(face)),
        Measure::Straight | Measure::StartX | Measure::StartY => None,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/cmd/timeline_rebuild_steps_tests.rs"]
mod tests;
