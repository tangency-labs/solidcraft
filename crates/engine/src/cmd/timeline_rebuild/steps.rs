//! The bodies of `cmd/timeline_rebuild.rs` read as a blank and what was done to it (#37827). What
//! can be taken off a body is [`cad_geom::peel`]'s to find and the kernel's to close
//! ([`solidcraft_kernel::delete_faces`]); once nothing is left to take off, the rest is the blank,
//! read as any straight or turned part is. The features are then put back in the other order, as
//! commands on sketches that hang on what is known of the body: its sizes, and the floors and
//! faces the features before made.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::circle_points::{HoleGrid, HoleRing, hole_grid, hole_ring};
use cad_geom::peel::{self, Blend, BlendSize, Boss, Cut, Hole, Seat};
use cad_geom::prism::{self, Curve, Profile};
use cad_geom::prism_rules::{Measure, Size};
use cad_geom::shell::Shell;
use cad_geom::turned::{self, Axis, HalfSection, Shape, Tolerance};
use cad_geom::vec_geom::{Vec2Geom, Vec3Geom};
use cad_values::{Plane, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_kernel::Body;

use super::straight::{self, Held, Place, Straight};
use super::{EXACT, Names, cancelled, dimensions, shell_of, turned_commands, xyz};
use crate::Result;
use crate::params::bad;
use crate::schema::timeline_rebuild::{
    DimensionKind, PlanCommand, PlanMeasure, PlanPlace, PlanStep, PlanUnresolved, ProposedDimension, StepKind, StepStatus, TimelineChoices,
    TimelineEnd, TimelineRepeats, TimelineStock,
};

/// The most features a body is taken apart into.
pub(super) const MAX_STEPS: usize = 500;

/// Something taken off a body, with its faces numbered as the body's.
enum Piece {
    Blend(Blend),
    /// Alike, on one face.
    Holes(Vec<Hole>),
    Cut(Box<Cut>),
    Boss(Box<Boss>),
}

struct Taken {
    piece: Piece,
    faces: Vec<usize>,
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
    /// What did not close, by its faces, since something last did.
    refused: BTreeMap<Vec<usize>, String>,
}

/// Takes `body` apart.
pub(super) fn peel(body: &Body, source: &Shell, tol: Tolerance, asked: &Asked<'_>, cmd: &str) -> Result<Peeled> {
    let of = (0..source.faces.len()).map(|f| vec![f]).collect();
    let mut p = Peel { source, tol, asked, cmd, body: body.clone(), shell: source.clone(), of, taken: Vec::new(), refused: BTreeMap::new() };
    let whole = asked.choices.stock == Some(TimelineStock::Box);
    let (mut stocks, mut around) = (Vec::new(), false);
    while p.taken.len() < MAX_STEPS {
        cancelled(cmd)?;
        if asked.onto.is_some_and(|o| p.shell.unlike(o, &p.tol).iter().all(Vec::is_empty)) {
            return Ok(p.done(Blank::Kept, stocks));
        }
        let (first, then) = p.candidates();
        if p.any(first)? {
            continue;
        }
        // With what is closed all round off, a body one profile explains is a blank, unless only
        // its box is to be.
        let blank = if asked.onto.is_none() { p.blank()? } else { None };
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
            None => break,
        }
    }
    Ok(p.done(Blank::Base, stocks))
}

impl Peel<'_> {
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

    /// What can come off: rounds, bevels, holes and what has a wall all round first; then what is
    /// open at a side, a bore about the axis the part may turn about, and what stands on a face.
    fn candidates(&self) -> (Vec<Vec<Piece>>, Vec<Vec<Piece>>) {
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
        (first, open)
    }

    /// Whether a wider outer round is about the same axis.
    fn turns_about(&self, axis: &Axis, radius: f64) -> bool {
        self.shell.faces.iter().any(|f| match f.shape {
            Shape::Cylinder { origin, axis: d, radius: r, outward: true } => {
                r > radius
                    && d.cross(axis.direction).len() <= 10.0 * self.tol.angle.max(1e-6)
                    && (origin - axis.origin).cross(axis.direction).len() <= self.tol.length
            }
            _ => false,
        })
    }

    fn faces_of(piece: &Piece) -> Vec<usize> {
        match piece {
            Piece::Blend(b) => b.faces.clone(),
            Piece::Holes(h) => h.iter().flat_map(|h| h.faces.iter().copied()).collect(),
            Piece::Cut(c) => c.faces.clone(),
            Piece::Boss(b) => b.faces.clone(),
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
                if faces.is_empty() || self.left_in(&faces) || self.refused.contains_key(&faces) {
                    continue;
                }
                match self.take(piece, &own, &faces) {
                    Ok(()) => return Ok(true),
                    Err(why) => {
                        self.refused.insert(faces, why);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Takes `piece` off, of the shell's faces `own` and the source's `faces`.
    fn take(&mut self, piece: Piece, own: &[usize], faces: &[usize]) -> std::result::Result<(), String> {
        let number = |f: usize| self.first(f);
        let piece = match piece {
            Piece::Blend(b) => b.renumbered(&number).map(Piece::Blend),
            Piece::Holes(h) => h.into_iter().map(|h| h.renumbered(&number)).collect::<Option<_>>().map(Piece::Holes),
            Piece::Cut(c) => c.renumbered(&number).map(|c| Piece::Cut(Box::new(c))),
            Piece::Boss(b) => b.renumbered(&number).map(|b| Piece::Boss(Box::new(b))),
        };
        let piece = piece.ok_or("a face beside it is none of the body's")?;
        let healed = solidcraft_kernel::delete_faces(&self.body, own).map_err(|e| e.to_string())?;
        if healed.is_surface() {
            return Err("the faces beside it do not close the gap".into());
        }
        let shell = shell_of(&healed, self.cmd)?;
        if shell.faces.len() >= self.shell.faces.len() || shell.is_empty() {
            return Err("the faces beside it do not close the gap".into());
        }
        let mut of = vec![Vec::new(); shell.faces.len()];
        let gone: BTreeSet<usize> = self.taken.iter().flat_map(|t| t.faces.iter()).chain(faces).copied().collect();
        for f in (0..self.source.faces.len()).filter(|f| !gone.contains(f)) {
            // Every face that stays is still there, whole or as part of a larger one.
            let held = shell.holder(self.source, f, &self.tol).and_then(|g| of.get_mut(g));
            held.ok_or("another face of the body would change with it")?.push(f);
        }
        (self.body, self.shell, self.of) = (healed, shell, of);
        self.taken.push(Taken { piece, faces: faces.to_vec() });
        self.refused.clear();
        Ok(())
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
            let taken: BTreeSet<usize> = self.taken.iter().flat_map(|t| t.faces.iter().copied()).collect();
            let mut open: BTreeSet<usize> = (0..self.source.faces.len()).filter(|f| !taken.contains(f)).collect();
            for (faces, why) in &self.refused {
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
        Peeled { blank, rest: self.body, stocks, left, taken: self.taken }
    }
}

/// `body` without each of `sets` of the faces of `source`, the last first: what a base feature is.
pub(super) fn without(body: &Body, source: &Shell, sets: &[Vec<usize>], tol: &Tolerance, cmd: &str) -> Result<Body> {
    let (mut body, mut shell) = (body.clone(), source.clone());
    for set in sets.iter().rev().filter(|s| !s.is_empty()) {
        cancelled(cmd)?;
        let mut faces: Vec<usize> = set.iter().filter_map(|&f| shell.holder(source, f, tol)).collect();
        faces.sort_unstable();
        faces.dedup();
        body = solidcraft_kernel::delete_faces(&body, &faces).map_err(|e| bad(cmd, format!("the base feature could not be made: {e}")))?;
        shell = shell_of(&body, cmd).map_err(|why| bad(cmd, why))?;
    }
    Ok(body)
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
    source: &'a Shell,
    tol: Tolerance,
    body: &'a str,
    choices: &'a TimelineChoices,
    /// The blank's corner, or the middle of its first end.
    origin: Vec3,
    axes: [Vec3; 3],
    levels: Vec<Level>,
    /// The blank's outer rounds, with the dimension of their diameter.
    rounds: Vec<(usize, String)>,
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

/// The steps that put everything back.
pub(super) fn written(source: &Shell, peeled: &Peeled, asked: &Asked<'_>, body: &str, tol: Tolerance) -> Written {
    let out = Written { steps: Vec::new(), dimensions: Vec::new(), measures: BTreeMap::new() };
    let axes = [asked.own.x, asked.own.y, asked.own.x.cross(asked.own.y)];
    let mut w = Writer { source, tol, body, choices: asked.choices, origin: Vec3::ZERO, axes, levels: Vec::new(), rounds: Vec::new(), out };
    let taken: BTreeSet<usize> = peeled.taken.iter().flat_map(|t| t.faces.iter().copied()).collect();
    let rest: Vec<usize> = (0..source.faces.len()).filter(|f| !taken.contains(f)).collect();
    match &peeled.blank {
        Blank::Straight(s) => w.straight(s, rest),
        Blank::Turned(s) => w.turned(s, rest),
        Blank::Kept => w.kept(StepKind::Other, StepStatus::Read, "Existing features", rest),
        Blank::Base => w.kept(StepKind::Base, StepStatus::Base, "Base feature", rest),
    }
    for t in in_order(source, &peeled.taken, asked.choices) {
        match &t.piece {
            Piece::Blend(b) => w.blend(b, &t.faces),
            Piece::Holes(h) => w.holes(h, &t.faces),
            Piece::Cut(c) => {
                let out = asked.choices.directions.iter().flatten().find(|d| t.faces.contains(&d.face)).map(|d| Vec3::from(d.out));
                let other = out.and_then(|o| c.or.iter().find(|c| c.normal.cross(o).len() <= 1e-6 * o.len() && c.normal.dot(o) > 0.0));
                w.cut(other.unwrap_or(c), c, &t.faces);
            }
            Piece::Boss(b) => w.boss(b, &t.faces),
        }
    }
    w.out
}

/// The pieces in the order they are put back: the last off first, but for those asked for before.
fn in_order<'a>(source: &Shell, taken: &'a [Taken], choices: &TimelineChoices) -> Vec<&'a Taken> {
    let mut order: Vec<&Taken> = taken.iter().rev().collect();
    let stands = |t: &Taken, on: &Taken| match &t.piece {
        Piece::Blend(_) => {
            t.faces.iter().filter_map(|&f| source.loops.get(f)).flatten().flatten().any(|s| s.beside.is_some_and(|b| on.faces.contains(&b)))
        }
        Piece::Holes(h) => h.iter().any(|h| h.mouth.is_some_and(|m| on.faces.contains(&m))),
        Piece::Cut(c) => c.mouth.is_some_and(|m| on.faces.contains(&m)),
        Piece::Boss(b) => on.faces.contains(&b.foot),
    };
    for &f in choices.first.iter().flatten().rev() {
        let Some(at) = order.iter().position(|t| t.faces.contains(&f)) else { continue };
        let t = order.remove(at);
        let after = order.iter().rposition(|on| stands(t, on)).map_or(0, |k| k + 1);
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
            value: Some(turned::nominal(measured, rounding(&self.tol))),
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
        }
    }

    fn level(&self, face: usize) -> Option<Level> {
        self.levels.iter().find(|l| l.face == face).cloned()
    }

    /// What lies at the origin of the blank's coordinate along `way`: a face, else the place.
    fn zero(&self, way: Vec3) -> PlanPlace {
        let here = |l: &&Level| l.way.cross(way).len() <= 1e-9 && l.at.abs() <= self.tol.length;
        self.levels.iter().find(here).map_or(PlanPlace::At(plain(self.origin.dot(way))), |l| PlanPlace::Face(l.face))
    }

    fn straight(&mut self, s: &Straight, faces: Vec<usize>) {
        let p = &s.profile;
        let (x, y, d) = (p.frame.x, p.frame.y, p.direction());
        (self.origin, self.axes) = (p.frame.origin, [x, y, d]);
        let of = |size: Size| s.rules.dimensions.iter().find(|d| d.size == size && d.drives).map(|_| straight::id_of(p, Some(size)));
        for (face, at, says) in [(p.ends[0], 0.0, None), (p.ends[1], p.depth(), Some("depth".to_owned()))] {
            self.levels.push(Level { face, way: d, at, says });
        }
        let far = p.size();
        for (at, side) in p.sides().filter(|(_, s)| matches!(s.curve, Curve::Line)) {
            let v = side.b - side.a;
            for (way, along, own, whole, wall) in
                [(x, v.x, side.a.x, (Measure::Width, far[0]), Measure::X), (y, v.y, side.a.y, (Measure::Height, far[1]), Measure::Y)]
            {
                if along.abs() > self.tol.length {
                    continue;
                }
                let says = if (own - whole.1).abs() <= self.tol.length {
                    s.rules.dimensions.iter().find(|d| d.size.what == whole.0 && d.drives).map(|d| straight::id_of(p, Some(d.size)))
                } else {
                    of(Size { what: wall, on: at })
                };
                for &face in &side.faces {
                    self.levels.push(Level { face, way, at: own, says: says.clone().filter(|_| own.abs() > self.tol.length) });
                }
            }
        }
        for mut d in s.dimensions() {
            d.step = Some("stock".into());
            let size = s.rules.dimensions.iter().map(|r| r.size).find(|r| straight::id_of(p, Some(*r)) == d.id);
            let depth = || PlanMeasure::Between { from: PlanPlace::Face(p.ends[0]), to: PlanPlace::Face(p.ends[1]), along: xyz(self.axes[2]) };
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
        let (x, d) = (plane.x, plane.y);
        (self.origin, self.axes) = (plane.origin, [x, d.cross(x), d]);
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
        let low = self.axes.map(|a| rim.iter().map(|p| p.dot(a)).fold(f64::INFINITY, f64::min));
        if low.iter().all(|l| l.is_finite()) {
            let [x, y, z] = self.axes;
            self.origin = x * low[0] + y * low[1] + z * low[2];
        }
        for &face in &faces {
            let Some(Shape::Plane { point, normal }) = self.source.faces.get(face).map(|f| f.shape) else { continue };
            if let Some(way) = self.axes.into_iter().find(|a| a.cross(normal).len() <= 1e-6) {
                self.levels.push(Level { face, way, at: (point - self.origin).dot(way), says: None });
            }
        }
        let id = if kind == StepKind::Base { "base" } else { "existing" };
        let step = self.step(id.into(), label.into(), kind, Vec::new(), faces, &[]);
        self.out.steps.push(PlanStep { status, ..step });
    }

    /// The plane `at` from the blank's origin along `way`, seen from `out`, one way or the other
    /// along it.
    fn sheet(&self, out: Vec3, way: Vec3, at: f64, says: Option<&str>) -> Sheet {
        let [x, y, d] = self.axes;
        // Seen from each side of the blank, with its own directions to the right and up.
        let sides = [(d, x, y), (d * -1.0, y, x), (x, y, d), (x * -1.0, d, y), (y, d, x), (y * -1.0, x, d)];
        let known = sides.into_iter().find(|(n, ..)| n.dot(out) > 1.0 - 1e-9);
        let (x, y) = known.map_or_else(
            || {
                let x = d.cross(out).normalized().unwrap_or_else(|| out.any_perp());
                (x, out.cross(x))
            },
            |(_, x, y)| (x, y),
        );
        let point = self.origin + way * at;
        let origin = match says {
            None => json!(xyz(point).map(plain)),
            Some(says) => {
                let one = |o: f64, w: f64| {
                    let (o, w) = (plain(o), plain(w));
                    let sum = says.contains(' ');
                    let term = if w.abs() == 1.0 && !sum { says.to_owned() } else { format!("({says}) * {}", w.abs()) };
                    match () {
                        () if w == 0.0 => json!(o),
                        () if o == 0.0 && w > 0.0 => json!(term),
                        () => json!(format!("{o} mm {} {term}", if w > 0.0 { '+' } else { '-' })),
                    }
                };
                let [ox, oy, oz] = xyz(self.origin);
                json!([one(ox, way.x), one(oy, way.y), one(oz, way.z)])
            }
        };
        Sheet { plane: json!({"origin": origin, "x_dir": xyz(x).map(plain), "y_dir": xyz(y).map(plain)}), at: Plane { origin: point, x, y } }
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
            && Vec3::from(*a).dot(along) > 0.0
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
        let zero = self.origin.dot(out);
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
                let at = from_origin(cut.at[0]) * out.dot(start.way);
                let sign = if out.dot(start.way) > 0.0 { '-' } else { '+' };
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
        let sides = || std::iter::once(first).chain(&first.or).map(|c| c.normal).filter(|n| n.dot(out) < 1.0 - 1e-9);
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
            let open = to.1.and_then(|f| open_at.contains(&f).then(|| self.level(f)).flatten()).and_then(|l| l.says.filter(|_| l.way.dot(way) > 0.0));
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
                    let whole = l.says.filter(|_| ways.get(axis).is_some_and(|w| l.way.dot(*w) > 0.0))?;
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
        let start = self.level(boss.foot).unwrap_or_else(|| Level { face: boss.foot, way: out, at: boss.at[0] - self.origin.dot(out), says: None });
        let sheet = self.sheet(out, start.way, start.at, start.says.as_deref());
        let Some(profile) = boss.profile(self.source, &sheet.at, &self.tol) else { return };
        let Some(drawn) = self.outline(&id, profile, &sheet, &[], [DimensionKind::BossX, DimensionKind::BossY], faces) else { return };
        let high = boss.at[1] - boss.at[0];
        let measure = PlanMeasure::Between { from: PlanPlace::Face(boss.foot), to: PlanPlace::Face(boss.top), along: xyz(out) };
        let own = self.dimension(&id, &format!("{id}_height"), DimensionKind::BossHeight, high, vec![boss.top], Some(measure));
        let up = out.dot(start.way);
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
        let start = h.mouth.and_then(|m| self.level(m)).unwrap_or_else(|| {
            // On a round face: from where that is highest over the hole.
            let round = self.source.beside(&h.faces).into_iter().find_map(|f| match self.source.shape(f) {
                Shape::Cylinder { origin, radius, outward: true, .. } => {
                    Some((f, (origin - self.origin).dot(out) + radius, (origin - self.origin).dot(out)))
                }
                _ => None,
            });
            let known = round.filter(|(_, _, off)| off.abs() <= self.tol.length);
            let says = known.and_then(|(f, ..)| self.rounds.iter().find(|(r, _)| *r == f)).map(|(_, d)| format!("{d} / 2"));
            let at = round.filter(|_| h.mouth.is_none()).map_or((h.axis.origin - self.origin).dot(out), |(_, at, _)| at);
            Level { face: usize::MAX, way: out, at, says }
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
            let at = on_sheet(&sheet.at, h.axis.origin);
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
                    let deep = w.dimension(&id, &own("counterbore_depth"), DimensionKind::SeatDepth, depth, vec![floor], measure);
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
                json!(self.dimension(&id, &format!("{id}_depth"), DimensionKind::HoleDepth, h.depth, h.floor.into_iter().collect(), measure));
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
        let on = |h: &Hole| on_sheet(at, h.axis.origin);
        let points: Vec<Vec2> = holes.iter().map(on).collect();
        let rows = || hole_grid(&points, self.tol.length).map(Repeat::Rows);
        let ring = || hole_ring(&points, self.tol.length).map(Repeat::Ring);
        if self.rounds.is_empty() { rows().or_else(ring) } else { ring().or_else(rows) }
    }

    /// The command that repeats the first of `holes`.
    fn pattern(&mut self, id: &str, label: &str, holes: &[Hole], repeat: &Repeat, at: &Plane) -> (String, Value) {
        let name = format!("{label} pattern");
        match repeat {
            Repeat::Rows(grid) => {
                let mut params = json!({"name": name, "features": [label]});
                for (k, (step, count)) in [grid.along, grid.across].into_iter().zip(grid.counts).enumerate().filter(|(_, (_, n))| *n > 1) {
                    let way = at.x * step.x + at.y * step.y;
                    let hole = |place: [usize; 2]| grid.places.iter().position(|p| *p == place).and_then(|i| holes.get(i)).map(|h| h.bore);
                    let next = if k == 0 { [1, 0] } else { [0, 1] };
                    let measure = hole([0, 0]).zip(hole(next)).zip(way.normalized()).map(|((a, b), along)| PlanMeasure::Between {
                        from: PlanPlace::Face(a),
                        to: PlanPlace::Face(b),
                        along: xyz(along),
                    });
                    let own = self.dimension(id, &format!("{id}_spacing"), DimensionKind::Spacing, step.len(), bores(holes), measure);
                    params[format!("dir{}", k + 1)] = json!(way.normalized().map(|w| xyz(w).map(plain)));
                    params[format!("count{}", k + 1)] = json!(count);
                    params[format!("spacing{}", k + 1)] = json!(own);
                }
                ("solid.pattern.rectangular".into(), params)
            }
            Repeat::Ring(ring) => {
                let centre = at.origin + at.x * ring.centre.x + at.y * ring.centre.y;
                let axis = json!({"origin": xyz(centre).map(plain), "dir": xyz(at.x.cross(at.y)).map(plain)});
                ("solid.pattern.circular".into(), json!({"name": name, "features": [label], "axis": axis, "count": holes.len()}))
            }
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
    Rows(HoleGrid),
    Ring(HoleRing),
}

impl Repeat {
    /// Which of the holes is the one placed.
    fn first(&self) -> usize {
        match self {
            Repeat::Rows(grid) => grid.places.iter().position(|p| *p == [0, 0]).unwrap_or(0),
            Repeat::Ring(ring) => ring.order.first().copied().unwrap_or(0),
        }
    }
}

/// Where `p` is on the sheet `at`.
fn on_sheet(at: &Plane, p: Vec3) -> Vec2 {
    let v = p - at.origin;
    Vec2::new(v.dot(at.x), v.dot(at.y))
}

fn bores(holes: &[Hole]) -> Vec<usize> {
    holes.iter().map(|h| h.bore).collect()
}

fn create(name: &str, plane: &Value) -> (String, Value) {
    ("sketch.create".into(), json!({"name": name, "plane": plane, "project_edges": false}))
}

/// The side an outline ends on at its left (0) or below (1), as a place, and its face.
fn low_side(p: &Profile, axis: usize) -> (PlanPlace, Option<usize>) {
    let least = |s: &prism::Side| s.drawn().into_iter().map(|p| if axis == 0 { p.x } else { p.y }).fold(f64::INFINITY, f64::min);
    let line = |s: &prism::Side| matches!(s.curve, Curve::Line);
    let most = |s: &prism::Side| s.drawn().into_iter().map(|p| if axis == 0 { p.x } else { p.y }).fold(f64::NEG_INFINITY, f64::max);
    let flat = |s: &prism::Side| line(s) && most(s) - least(s) <= 1e-4 * (1.0 + s.a.dist(s.b));
    let outer = || p.sides().filter(|(at, _)| at.0 == 0).map(|(_, s)| s);
    let lowest = outer().map(least).fold(f64::INFINITY, f64::min);
    let there = |s: &&prism::Side| least(s) - lowest <= 1e-4;
    let straight = outer().filter(there).find(|s| flat(s)).and_then(|s| s.faces.first());
    let round = || outer().filter(there).find(|s| !line(s)).and_then(|s| s.faces.first());
    match (straight, round()) {
        (Some(&f), _) => (PlanPlace::Face(f), Some(f)),
        (None, Some(&f)) => (PlanPlace::Before(f), Some(f)),
        (None, None) => (PlanPlace::At(0.0), None),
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
