//! Where two surfaces would meet if each ran on past its edges: Intersection Curve with `past_edge`.
//!
//! Each surface is continued as Mutual Trim's extend continues it, by the same function
//! ([`crate::surface_extend::continued_until`]: naturally, on its own surface), and the curve is the
//! imprint's, as without the option ([`crate::intersection::met`]). So wherever a trim with extend brings
//! the two together, they meet on this curve. Neither surface is changed.
//!
//! What is continued is a side that faces the other surface ([`crate::surface_trim::sides_facing`]): one
//! that heads toward it and that the line runs along, within half a right angle; where every side leans
//! more and the two don't meet at all, the one that leans least. A side that doesn't head toward the other
//! is never continued, and a side the line runs out through (an upright or a flaring side of a wall that
//! stands through a floor) is where the surface ends beside it, whatever its middle leans: the curve ends
//! there, not at the end of a floor wider than the wall ([`Stops::out`]).
//!
//! A continuation is long enough once the curve is whole ([`runs_past`]): no far edge crosses the other's
//! surface within its bounds, where a longer one could give more of the curve, also past a hole or a
//! notch in the way. That is proved by the kernel's bound where it has one, and read at points where not
//! ([`FarEdge::crosses`]).
//!
//! Nothing here asks which surface was picked first, nor in what order a surface holds its edges: each
//! side of either that faces the other is continued alone, up to the other as it is, and every line found
//! is given; where none is, the two sides nearest each other are continued together, as Mutual Trim does.
//! Last, sides that reached nothing so far are continued together with those that did. Two lines that lie
//! on each other in part are one, found from two sides: those are continued together ([`Past::whole`]).
//!
//! Mutual Trim's extend shares the continuation ([`crate::surface_extend::Facing`]), what heads toward the
//! other, the nearest pair and how far a further side is looked at. Not its first choice, by the distance
//! of the sides' middles alone: with the sides chosen here, it would build saved trims otherwise.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Edge, Loop};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::distance::Members;
use crate::intersection::{Met, edge_box, lies_on, met, part, part_lies_on};
use crate::splitface::ToolSide;
use crate::surface_extend::{Common, Facing, Shown, continued_until, on_tolerance};
use crate::surface_trim::{Boundary, boundary, halted, joined_at_vertices, near_reach, nearest_pair, on_one_surface, run_from, runs_along};
use crate::surface_trim::{said, sides_facing, touch_of};
use crate::{KernelError, Result, SplitTool};

pub use solidcraft_kernel_api::op_values::MeetingPast;

/// How often the ends of a line are looked at again for a side that stops it ([`Past::run_on`]): each
/// time takes in at least one side more, a line has two ends on two surfaces, and the last look
/// finds none.
const ROUNDS: usize = 5;

/// The share of an edge of the curve, from its end, at which its direction there is read.
const NEAR_END: f64 = 1.0 / 64.0;

/// Into how many pieces a far edge the kernel has no bound for is first read to see where it crosses the
/// other surface ([`FarEdge::crosses`]).
const PIECES: usize = 32;

/// How many pieces of one far edge are halved at most to tell whether it crosses the other surface
/// ([`FarEdge::crosses`]): enough for one that runs along it a thousandth of its length away.
const HALVED: usize = 4096;

/// Where `a` (or its faces `a_face`) meets `b` (or its faces `b_face`), each continued past its edges
/// where it stops short of the other: [`crate::meeting_edges`]' edges, whole. Where they already meet,
/// what they meet along is part of the answer, run on where a side facing the other cut it short.
/// [`MeetingPast::cut_short`] where some of the curve may be missing: a side that faces the other couldn't
/// be continued, or not far enough, or is left as it is though it would meet the other farther off
/// ([`Past::farther`]).
///
/// A solid has no edge to run on past: it is met as it is, and only the other is continued. One face
/// of a solid runs on as a surface of its own; the solid is not touched.
///
/// # Errors
/// [`KernelError::Invalid`] where they don't meet however far each is continued, with why where an
/// extension was refused; [`KernelError::Stopped`]; the kernel's failures.
pub fn meeting_edges_past(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<MeetingPast> {
    for x in [a, b] {
        x.require_brep("intersection curve")?;
    }
    let (a, b) = (part(a, a_face)?, part(b, b_face)?);
    let mut past = Past::new([&a, &b])?;
    let as_is = met(&a, None, &b, None)?;
    let apart = as_is.is_empty();
    if !apart {
        past.run_on([Vec::new(), Vec::new()], Reached { set: as_is, whole: true }, f64::INFINITY)?;
    }
    let settled = past.taken.clone();
    // Sides that stop short though the two meet elsewhere (the other end of an arch) are continued no
    // farther than Mutual Trim looks for them; one that would meet the other farther off is told.
    let near = near_reach([&a, &b]);
    let within = if past.found.is_empty() { f64::INFINITY } else { near };
    let facing = [past.facing(0, apart)?, past.facing(1, apart)?];
    for (x, sides) in facing.iter().enumerate() {
        for side in sides {
            let side = past.not_out(x, side);
            if side.is_empty() {
                continue;
            }
            let side = &past.that_reach(x, &side, within)?;
            let all = side.concat();
            if past.taken(x, &all) || past.extended_at(alone(x, all), within)? || side.len() == 1 {
                continue;
            }
            // Runs that meet in a corner and don't reach together may each reach alone.
            for run in side {
                past.extended_at(alone(x, run.clone()), within)?;
            }
        }
    }
    if past.found.is_empty() {
        let [mut of_a, mut of_b] = facing.each_ref().map(|sides| sides.iter().map(|side| side.concat()).collect::<Vec<_>>());
        past.none_faces = of_a.is_empty() && of_b.is_empty();
        while let Some(pair) = nearest_pair(&mut of_a, &mut of_b) {
            let within = if past.found.is_empty() { f64::INFINITY } else { near };
            past.extended_at(pair, within)?;
        }
    }
    // A side that reaches nothing alone may reach what the other one was continued to: a floor with a
    // step in it, short along part of a wall that is itself short of all of it.
    if !past.found.is_empty() {
        let mut all = past.grown.clone();
        let mut left = false;
        for ((((all, sides), grown), settled), out) in all.iter_mut().zip(&facing).zip(&past.grown).zip(&settled).zip(&past.out) {
            let open = sides.iter().flatten().flatten().filter(|p| !grown.contains(p) && !settled.contains(p) && !out.contains(p));
            all.extend(open);
            left |= all.len() > grown.len();
        }
        if left && all.iter().all(|at| !at.is_empty()) {
            past.extended_at(all, near)?;
        }
    }
    past.drawn(chord)
}

/// The sides to continue when it is `side` of surface `x` (0 or 1) alone.
fn alone(x: usize, side: Vec<Vec3>) -> [Vec<Vec3>; 2] {
    if x == 0 { [side, Vec::new()] } else { [Vec::new(), side] }
}

/// One edge of the curve: the imprinted body that holds it, its index there, and the sides that were
/// continued to it.
struct Line {
    cut: Rc<Body>,
    edge: usize,
    at: Rc<[Vec<Vec3>; 2]>,
}

/// The sides of `a` and those of `b`, each once.
fn both(a: &[Vec<Vec3>; 2], b: &[Vec<Vec3>; 2]) -> [Vec<Vec3>; 2] {
    let mut all = a.clone();
    for (all, more) in all.iter_mut().zip(b) {
        for p in more {
            if !all.contains(p) {
                all.push(*p);
            }
        }
    }
    all
}

/// What two surfaces, continued so far, meet along ([`Past::search`]).
struct Reached {
    set: Vec<Met>,
    /// Whether that is all of it. Not where they couldn't be continued far enough to tell.
    whole: bool,
}

/// The sides of the two surfaces that ends of the curve stop at ([`Past::stops`]).
struct Stops {
    at: [Vec<Vec3>; 2],
    /// Those the curve runs out through instead of along: where the surface ends beside it.
    out: [Vec<Vec3>; 2],
    /// Whether the other surface goes on past one of those ends.
    goes_on: bool,
}

/// The curve of two surfaces as it is looked for.
struct Past<'a> {
    bodies: [&'a Body; 2],
    /// The boundary of each; no edges for a solid.
    rims: [Boundary; 2],
    /// Whether each lies on one surface.
    one: [bool; 2],
    found: Vec<Line>,
    /// The middles of the edges of each looked at already, and of those continued to what was found.
    taken: [Vec<Vec3>; 2],
    grown: [Vec<Vec3>; 2],
    /// The middles of the edges of each that the curve runs out through ([`Stops::out`]): never continued.
    out: [Vec<Vec3>; 2],
    cut_short: bool,
    /// Whether neither has a side that faces the other.
    none_faces: bool,
    /// The sides that couldn't be continued, and why the first couldn't.
    refused: Vec<[Vec<Vec3>; 2]>,
    why: Option<KernelError>,
    /// The longest continuation tried.
    looked: Cell<f64>,
    /// The searches that found nothing new, since something was last found ([`Past::search`]).
    missed: RefCell<Vec<Missed>>,
}

/// The lengths at which the surfaces continued at the sides `at` were too short, each built and asked.
struct Missed {
    at: [Vec<Vec3>; 2],
    lengths: Vec<f64>,
}

impl<'a> Past<'a> {
    fn new(bodies: [&'a Body; 2]) -> Result<Self> {
        let [a, b] = bodies;
        Ok(Past {
            bodies,
            rims: [boundary(a)?, boundary(b)?],
            one: [on_one_surface(a), on_one_surface(b)],
            found: Vec::new(),
            taken: [Vec::new(), Vec::new()],
            grown: [Vec::new(), Vec::new()],
            out: [Vec::new(), Vec::new()],
            cut_short: false,
            none_faces: false,
            refused: Vec::new(),
            why: None,
            looked: Cell::new(0.0),
            missed: RefCell::new(Vec::new()),
        })
    }

    /// The other surface of the two.
    fn other(x: usize) -> usize {
        1 - x
    }

    /// Whether surface `x` can be continued at all: a surface body with an edge to go past.
    fn runs_on(&self, x: usize) -> bool {
        self.bodies[x].is_surface() && !self.rims[x].edges.is_empty()
    }

    /// The sides of surface `x` that face the other, each by its runs of edges ([`sides_facing`]). `apart`:
    /// the two don't meet as they are, so where every side leans, the one that leans least is one.
    fn facing(&self, x: usize, apart: bool) -> Result<Vec<Vec<Vec<Vec3>>>> {
        if !self.runs_on(x) {
            return Ok(Vec::new());
        }
        let y = Self::other(x);
        sides_facing(self.bodies[x], self.bodies[y], self.one[y], apart)
    }

    /// The runs of `side` of surface `x` that the curve doesn't run out through.
    fn not_out(&self, x: usize, side: &[Vec<Vec3>]) -> Vec<Vec<Vec3>> {
        side.iter().filter(|run| !run.iter().any(|p| self.out[x].contains(p))).cloned().collect()
    }

    /// Whether `side` of surface `x` was looked at already.
    fn taken(&self, x: usize, side: &[Vec3]) -> bool {
        side.iter().any(|p| self.taken[x].contains(p))
    }

    /// The two surfaces continued at the sides `at`, no more than `within`, and what they then meet
    /// along run on ([`Past::run_on`]): whether they meet. Sides that can't be continued are kept in
    /// mind ([`Past::drawn`]); a stop or a failure inside ([`halted`]) is passed on.
    fn extended_at(&mut self, at: [Vec<Vec3>; 2], within: f64) -> Result<bool> {
        match self.search(&at, within, &[]) {
            Ok(Some(reached)) => self.run_on(at, reached, within).map(|()| true),
            Ok(None) => {
                self.cut_short |= self.farther(&at, within)?;
                self.take(&at);
                Ok(false)
            }
            Err(e) if halted(&e) => Err(e),
            Err(e) => {
                self.take(&at);
                self.refused.push(at);
                self.why.get_or_insert(e);
                Ok(false)
            }
        }
    }

    /// Whether the two surfaces continued at the sides `at`, which meet along nothing new within `within`,
    /// would farther off: a line left out of the curve, as the two already meet elsewhere. It is looked
    /// for, not guessed: `false` where the surfaces can't be continued so far, as nothing is known then.
    fn farther(&self, at: &[Vec<Vec3>; 2], within: f64) -> Result<bool> {
        if within.is_infinite() {
            return Ok(false);
        }
        match self.search(at, f64::INFINITY, &[]) {
            Err(e) if halted(&e) => Err(e),
            met => Ok(matches!(met, Ok(Some(_)))),
        }
    }

    /// The runs of `side` of surface `x` to continue together. On a surface of several faces, runs that
    /// share a corner may face different ones: a floor short of a box heads toward the box's front, and
    /// its other two sides toward the box's sides, which they pass beside. So only those that reach the
    /// other alone, where some do; one that can't be continued is kept, to be told, and one left out that
    /// would reach it farther off is told ([`Past::farther`]).
    fn that_reach(&mut self, x: usize, side: &[Vec<Vec3>], within: f64) -> Result<Vec<Vec<Vec3>>> {
        if side.len() > 1 && !self.one[Self::other(x)] {
            let (mut reach, mut any, mut left) = (Vec::with_capacity(side.len()), false, Vec::new());
            for run in side {
                match self.search(&alone(x, run.clone()), within, &[]) {
                    Ok(None) => left.push(run),
                    Err(e) if halted(&e) => return Err(e),
                    met => {
                        any |= met.is_ok();
                        reach.push(run.clone());
                    }
                }
            }
            if any {
                for run in left {
                    self.cut_short |= self.farther(&alone(x, run.clone()), within)?;
                }
                return Ok(reach);
            }
        }
        Ok(side.to_vec())
    }

    fn take(&mut self, at: &[Vec<Vec3>; 2]) {
        for (taken, at) in self.taken.iter_mut().zip(at) {
            taken.extend(at);
        }
    }

    /// What the surfaces continued at `at` meet along (`reached`), run on past each side that stops it
    /// ([`Past::past_stops`]) and as one with what was found of the same line ([`Past::whole`]), taken in.
    fn run_on(&mut self, at: [Vec<Vec3>; 2], reached: Reached, within: f64) -> Result<()> {
        let (at, reached) = self.past_stops(at, reached, within)?;
        let (at, Reached { set, whole }) = self.whole(at, reached, within)?;
        self.cut_short |= !whole;
        self.take(&at);
        self.grown = both(&self.grown, &at);
        // What was too short was told against what was found, which changes now.
        self.missed.get_mut().clear();
        self.keep(set, &Rc::new(at))
    }

    /// An end of the curve `reached` on a side that faces the other surface is that side stopping short, not
    /// the surface ending beside it. That side is continued too, all of them together, until no end is left
    /// on one; kept as far as it came, and not whole, where they can't be. Whole where the other surface ends
    /// at the same point: there is no more of the curve there. The sides it runs out through are kept in
    /// mind ([`Stops::out`]).
    fn past_stops(&mut self, mut at: [Vec<Vec3>; 2], mut reached: Reached, within: f64) -> Result<([Vec<Vec3>; 2], Reached)> {
        for _ in 0..ROUNDS {
            let stops = self.stops(&reached.set, &at)?;
            self.out = both(&self.out, &stops.out);
            if stops.at.iter().all(Vec::is_empty) {
                return Ok((at, reached));
            }
            let wider = both(&at, &stops.at);
            self.take(&wider);
            match self.search(&wider, within, &reached.set) {
                Ok(Some(more)) => (at, reached) = (wider, more),
                Err(e) if halted(&e) => return Err(e),
                Ok(None) | Err(_) => {
                    reached.whole &= !stops.goes_on;
                    return Ok((at, reached));
                }
            }
        }
        reached.whole = false;
        Ok((at, reached))
    }

    /// `reached` with the lines found that lie on one of its lines in part, neither all of the other: one
    /// line, found from two sides of a surface, each of which ends where the other isn't continued. The sides
    /// of both are continued together. Where they can't be, or don't show it whole, the longer of the two
    /// stays, and it isn't whole: never two on each other.
    fn whole(&mut self, mut at: [Vec<Vec3>; 2], mut reached: Reached, within: f64) -> Result<([Vec<Vec3>; 2], Reached)> {
        for _ in 0..=self.found.len() {
            let on = self.in_part_on(&reached.set)?;
            if on.is_empty() {
                return Ok((at, reached));
            }
            let wider = on.iter().filter_map(|(_, _, i)| self.found.get(*i)).fold(at.clone(), |all, line| both(&all, &line.at));
            if wider == at {
                break;
            }
            // Each was reached alone, so how far both are to be continued is known not to be too far.
            match self.search(&wider, f64::INFINITY, &reached.set) {
                Ok(Some(more)) => (at, reached) = self.past_stops(wider, more, within)?,
                Err(e) if halted(&e) => return Err(e),
                Ok(None) | Err(_) => break,
            }
        }
        // One pair at a time: what gives way may be on others too.
        while let Some((met, edge, line)) = self.in_part_on(&reached.set)?.pop() {
            reached.whole = false;
            let (Some(set), Some(found)) = (reached.set.get_mut(met), self.found.get(line)) else { break };
            if length_of(&set.cut, edge)? > length_of(&found.cut, found.edge)? {
                self.found.remove(line);
            } else {
                set.edges.retain(|e| *e != edge);
            }
        }
        Ok((at, reached))
    }

    /// The edges of `set` that lie on a line found in part only ([`in_part`]): each by its place in `set`,
    /// its index there and the line's place.
    fn in_part_on(&self, set: &[Met]) -> Result<Vec<(usize, usize, usize)>> {
        let mut out = Vec::new();
        for (i, line) in self.found.iter().enumerate() {
            let of = |met: &Body| on_tolerance(&line.cut, met).max(on_tolerance(met, &line.cut));
            for (m, met) in set.iter().enumerate() {
                for &edge in &met.edges {
                    if in_part((&met.cut, edge), (&line.cut, line.edge), of(&met.cut))? {
                        out.push((m, edge, i));
                    }
                }
            }
        }
        Ok(out)
    }

    /// The surfaces continued at the sides `at` until they meet along something `known` doesn't hold,
    /// all of it ([`runs_past`]): what they then meet along. Where no length shows all of it, what one
    /// does show whose ends lie off the far edges of what was continued, as not whole: the longest with
    /// no more lines than the shortest has, as another line may be a second crossing. A length these sides
    /// were too short at before, with nothing found since, still is, and isn't built again: a search for
    /// one farther off ([`Past::farther`]) goes on where the one before ended.
    fn search(&self, at: &[Vec<Vec3>; 2], within: f64, known: &[Met]) -> Result<Option<Reached>> {
        let ([a, b], [at_a, at_b]) = (self.bodies, at);
        let tol = on_tolerance(a, b).max(on_tolerance(b, a));
        let mut looked = self.looked.get();
        let mut part: Option<(f64, usize, Vec<Met>)> = None;
        let before: Vec<f64> = self.missed.borrow().iter().filter(|m| m.at == *at).flat_map(|m| m.lengths.iter().copied()).collect();
        let mut asked = Vec::new();
        let found = continued_until([&Facing { body: a, at: at_a }, &Facing { body: b, at: at_b }], within, &before, |length, shown| {
            looked = looked.max(length);
            asked.push(length);
            #[cfg(test)]
            BUILT.with(|b| b.borrow_mut().push((at.clone(), length)));
            let [sa, sb] = shown;
            let set = met(&sa.body, None, &sb.body, None)?;
            let mut lines = 0usize;
            for met in &set {
                for shown in shown {
                    if touches_far_edge(met, shown)? {
                        return Ok(Common::TooShort);
                    }
                }
                let mut fresh = Vec::new();
                for &edge in &met.edges {
                    if !covered(&met.cut, edge, known, tol)? && !self.holds(&met.cut, edge, tol)? {
                        let vertices = met.cut.record().edges.get(edge).map(|e| e.vertices).ok_or_else(|| lost(edge))?;
                        fresh.push((edge, vertices));
                    }
                }
                lines += joined_at_vertices(fresh).len();
            }
            if lines == 0 {
                return Ok(Common::TooShort);
            }
            if !(runs_past(sa, &sb.body)? && runs_past(sb, &sa.body)?) {
                if part.as_ref().is_none_or(|(least, count, _)| if length > *least { lines <= *count } else { lines < *count }) {
                    part = Some((length, lines, set));
                }
                return Ok(Common::TooShort);
            }
            Ok(if lines == 1 { Common::Once(set) } else { Common::More(set) })
        });
        self.looked.set(looked);
        match found {
            Ok(Some(set)) => Ok(Some(Reached { set, whole: true })),
            Err(e) if halted(&e) => Err(e),
            found => match part {
                Some((_, _, set)) => Ok(Some(Reached { set, whole: false })),
                None => {
                    // Too short at every length asked, whatever else is known besides.
                    if found.is_ok() && known.is_empty() {
                        self.missed.borrow_mut().push(Missed { at: at.clone(), lengths: asked });
                    }
                    found.map(|_| None)
                }
            },
        }
    }

    /// The sides, besides those at `at`, that an end of `set` lies on and that the curve runs along there
    /// ([`runs_along`]), read a little way in from the end. A side the curve itself lies on (the surface
    /// ends on the other there) stops nothing, and an edge of a hole can't be continued: the surface ends
    /// there. The other surface goes on past an end unless it ends there too, at a hole or at a side the
    /// curve runs out through. A side is one or the other by the angle where the curve ends on it.
    fn stops(&self, set: &[Met], at: &[Vec<Vec3>; 2]) -> Result<Stops> {
        let mut stops = Stops { at: [Vec::new(), Vec::new()], out: [Vec::new(), Vec::new()], goes_on: false };
        let boxes = [0usize, 1].map(|x| self.rims[x].edge_ids.iter().map(|id| boxed(self.bodies[x], *id)).collect::<Vec<_>>());
        for met in set {
            let record = met.cut.record();
            for &edge in &met.edges {
                let e = record.edges.get(edge).ok_or_else(|| lost(edge))?;
                let curve = curve_of(e)?;
                let point = |fraction: f64| curve.at(e.interval, fraction).map(|(p, _)| p).ok_or_else(|| lost(edge));
                for (end, vertex) in [(0.0f64, e.vertices[0]), (1.0, e.vertices[1])] {
                    // Where two edges of the curve join, it goes on.
                    let joined = |other: &usize| *other != edge && record.edges.get(*other).is_some_and(|o| o.vertices.contains(&vertex));
                    if e.vertices[0] == e.vertices[1] || met.edges.iter().any(joined) {
                        continue;
                    }
                    let (p, inside, middle) = (point(end)?, point((end - NEAR_END).abs())?, point(0.5)?);
                    let (mut along, mut ends_there) = ([Vec::new(), Vec::new()], [false; 2]);
                    for x in (0..2).filter(|x| self.runs_on(*x)) {
                        let (body, rim, touch) = (self.bodies[x], &self.rims[x], touch_of(self.bodies[x]).max(touch_of(&met.cut)));
                        // An edge of its face's first loop, as [`crate::surface_trim::sides_facing`] takes them.
                        let outer = |id: usize| body.record().edges.get(id).and_then(|e| e.uses.first()).is_some_and(|u| u.r#loop == 0);
                        for (k, (((mid, _), id), hold)) in rim.edges.iter().zip(&rim.edge_ids).zip(&boxes[x]).enumerate() {
                            let off = |q: Vec3| off_edges(q, body, &[*id], edge);
                            if at[x].contains(mid) || !may_touch(*hold, p, touch) || off(p)? > touch || off(middle)? <= touch {
                                continue;
                            }
                            if outer(*id) && runs_along(off(inside)?, (inside - p).len()) {
                                along[x].extend(run_from(rim, k));
                            } else {
                                ends_there[x] = true;
                                stops.out[x].extend(run_from(rim, k));
                            }
                        }
                    }
                    let [a_ends, b_ends] = ends_there;
                    stops.goes_on |= (!along[0].is_empty() && !b_ends) || (!along[1].is_empty() && !a_ends);
                    for ((stopped, along), at) in stops.at.iter_mut().zip(along).zip(at) {
                        for mid in along {
                            if !stopped.contains(&mid) && !at.contains(&mid) {
                                stopped.push(mid);
                            }
                        }
                    }
                }
            }
        }
        Ok(stops)
    }

    /// Whether edge `edge` of `cut` lies on one of the lines found, all along.
    fn holds(&self, cut: &Body, edge: usize, tol: f64) -> Result<bool> {
        for line in &self.found {
            if lies_on(cut, edge, &line.cut, &[line.edge], tol)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Takes the edges of `set` in, which the sides `at` were continued to, but for those a line found
    /// covers; a line one of them covers gives its place to it.
    fn keep(&mut self, set: Vec<Met>, at: &Rc<[Vec<Vec3>; 2]>) -> Result<()> {
        let tol = on_tolerance(self.bodies[0], self.bodies[1]).max(on_tolerance(self.bodies[1], self.bodies[0]));
        for met in set {
            let cut = Rc::new(met.cut);
            for edge in met.edges {
                if self.holds(&cut, edge, tol)? {
                    continue;
                }
                let mut place = None;
                let mut kept = Vec::with_capacity(self.found.len() + 1);
                for line in std::mem::take(&mut self.found) {
                    if lies_on(&line.cut, line.edge, &cut, &[edge], tol)? {
                        place.get_or_insert(kept.len());
                    } else {
                        kept.push(line);
                    }
                }
                let place = place.unwrap_or(kept.len());
                kept.insert(place, Line { cut: Rc::clone(&cut), edge, at: Rc::clone(at) });
                self.found = kept;
            }
        }
        Ok(())
    }

    /// The curve found, or why there is none and what to do. A side that faces the other, couldn't be
    /// continued and is on none of what was found may leave some of it out.
    fn drawn(mut self, chord: f64) -> Result<MeetingPast> {
        if self.found.is_empty() {
            const TO_DO: &str = "move or extend one of them so that they face each other, or pick other faces";
            if self.none_faces {
                return Err(KernelError::Invalid(format!(
                    "the two don't meet, and no edge of either heads toward the other to continue past: {TO_DO}"
                )));
            }
            let why = self.why.map(|e| format!(" ({})", said(&e))).unwrap_or_default();
            return Err(KernelError::Invalid(format!(
                "the two don't meet, and neither do they when continued past the edges that face each other, up to {:.3} mm{why}: {TO_DO}",
                self.looked.get()
            )));
        }
        let left = |at: &[Vec<Vec3>; 2]| at.iter().zip(&self.grown).any(|(side, grown)| side.iter().any(|p| !grown.contains(p)));
        self.cut_short |= self.refused.iter().any(left);
        let mut edges = Vec::with_capacity(self.found.len());
        for line in &self.found {
            // One curve, whichever surface's imprint shows a part of it.
            edges.extend(crate::intersection::drawn(&line.cut, &[line.edge], chord, false)?);
        }
        Ok(MeetingPast { edges, cut_short: self.cut_short })
    }
}

/// Whether the surface `long`, as continued, has run past all of `other` that it could still come to:
/// none of its far edges crosses the surface of `other` within the bounds of `other`. Where one does,
/// the curve ends at the crossing, and goes on with a longer continuation: seen as an end of the curve
/// ([`touches_far_edge`]), unless `other` has a hole, a notch or a gap between two sheets just there. A
/// crossing outside those bounds is where the curve has left `other`. By the surface of `other`,
/// extended, where it lies on one, else by that of each face within the bounds of the face's edges. The
/// bounds are a box, so a longer continuation than needed may be asked for: it has the same curve.
fn runs_past(long: &Shown, other: &Body) -> Result<bool> {
    if long.far.is_empty() {
        return Ok(true);
    }
    let far = long.far.iter().map(|&edge| FarEdge::read(&long.body, edge)).collect::<Result<Vec<_>>>()?;
    let touch = touch_of(&long.body).max(touch_of(other));
    let one = on_one_surface(other);
    let faces = if one { 1 } else { other.face_count() };
    for face in 0..faces {
        let of_face = if one { None } else { edges_bounds(other, face) };
        let bounds = of_face.unwrap_or_else(|| other.outline_bounds()).inflated(touch);
        // Those whose box is proved to be out of reach need no more.
        let near: Vec<&FarEdge> = far.iter().filter(|e| e.hold.is_none_or(|hold| hold.meets(&bounds))).collect();
        if near.is_empty() {
            continue;
        }
        let tool = SplitTool::Face { body: other, face };
        let side = match ToolSide::of(&tool, &long.body) {
            Err(e) if !halted(&e) => ToolSide::of_as_it_is(&tool, &long.body)?,
            side => side?,
        };
        for edge in near {
            if edge.crosses(&side, &bounds, touch)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// A far edge of a continued surface, to tell whether it crosses the other ([`runs_past`]).
struct FarEdge {
    edge: usize,
    curve: ExactCurve,
    record: (Curve, [f64; 2]),
    /// A box proved to hold it ([`edge_box`]), where there is one.
    hold: Option<Aabb3>,
}

impl FarEdge {
    fn read(body: &Body, edge: usize) -> Result<Self> {
        let e = body.record().edges.get(edge).ok_or_else(|| lost(edge))?;
        Ok(FarEdge { edge, curve: curve_of(e)?, record: (e.parameters().clone(), e.interval), hold: edge_box(e) })
    }

    /// The point at the share `share` of the edge.
    fn at(&self, share: f64) -> Result<Vec3> {
        self.curve.at(self.record.1, share).map(|(p, _)| p).ok_or_else(|| lost(self.edge))
    }

    /// Whether it crosses or touches the surface `side` tells the sides of, within `bounds`, or can't be proved
    /// not to: `false` only where the kernel proves all of it farther than `touch` from that surface
    /// ([`ToolSide::clear_of`]). An edge that runs along the surface very near it, by about a thousandth of its
    /// length, isn't proved not to touch it.
    ///
    /// The kernel has no bound for a traced intersection curve, nor for a turned surface that is no cylinder,
    /// cone, sphere or torus. Only such an edge is read at points instead ([`FarEdge::seems_to_cross`]): one
    /// whose bound the kernel refuses isn't proved clear, and a failure inside it is passed on.
    fn crosses(&self, side: &ToolSide, bounds: &Aabb3, touch: f64) -> Result<bool> {
        match side.clear_of(std::slice::from_ref(&self.record), bounds, touch)? {
            Some(clear) => Ok(!clear),
            None => self.seems_to_cross(side, bounds, touch),
        }
    }

    /// [`FarEdge::crosses`] read at points: no proof. A piece of the edge between two of them crosses where they
    /// lie on the two sides, or one of them on the surface (within `touch`). A piece with both ends on one side
    /// may cross twice between them, but only where they are no farther from the surface together than the piece
    /// is long: it is halved until it does or can't, its length taken as at most twice the distance between
    /// its ends. So a bend tighter than that within a [`PIECES`]th of the edge can be missed. Where the
    /// distance of a point can't be read, or after [`HALVED`] halvings, it is taken to cross.
    fn seems_to_cross(&self, side: &ToolSide, bounds: &Aabb3, touch: f64) -> Result<bool> {
        let read = |share: f64| self.at(share).map(|p| (share, p, side.near(p)));
        let ends = (0..=PIECES).map(|i| read(i as f64 / PIECES as f64)).collect::<Result<Vec<_>>>()?;
        let mut pieces: Vec<_> = ends.iter().copied().zip(ends.iter().copied().skip(1)).collect();
        let mut halved = 0usize;
        while let Some((from, to)) = pieces.pop() {
            let ((s, p, near_p), (t, q, near_q)) = (from, to);
            let (way, hold) = ((q - p).len(), [p, q].into_iter().collect::<Aabb3>());
            if !hold.inflated(way).meets(bounds) {
                continue;
            }
            let (Some((off_p, side_p)), Some((off_q, side_q))) = (near_p, near_q) else { return Ok(true) };
            if hold.meets(bounds) && (side_p.abs().min(side_q.abs()) <= touch || (side_p < 0.0) != (side_q < 0.0)) {
                return Ok(true);
            }
            if way <= touch || off_p + off_q > 2.0 * way {
                continue;
            }
            if halved == HALVED {
                return Ok(true);
            }
            halved += 1;
            let middle = read(0.5 * (s + t))?;
            pieces.extend([(from, middle), (middle, to)]);
        }
        Ok(false)
    }
}

/// Whether edge `edge` of `cut` and edge `on` of `line` lie on each other along a part, and neither does
/// all along: an end of one lies inside the other, which runs on along the first from there.
fn in_part((cut, edge): (&Body, usize), (line, on): (&Body, usize), tol: f64) -> Result<bool> {
    if lies_on(cut, edge, line, &[on], tol)? || lies_on(line, on, cut, &[edge], tol)? {
        return Ok(false);
    }
    Ok(starts_on((cut, edge), (line, on), tol)? || starts_on((line, on), (cut, edge), tol)?)
}

/// Whether an end of edge `a` of `x` lies on edge `b` of `y`, and `b` lies on `a` from there to one of its
/// own ends. Two that go on from each other end to end don't.
fn starts_on((x, a): (&Body, usize), (y, b): (&Body, usize), tol: f64) -> Result<bool> {
    let (ea, eb) = (x.record().edges.get(a).ok_or_else(|| lost(a))?, y.record().edges.get(b).ok_or_else(|| lost(b))?);
    let (ca, cb, [from, to]) = (curve_of(ea)?, curve_of(eb)?, eb.interval);
    for end in [0.0f64, 1.0] {
        let p = ca.at(ea.interval, end).map(|(p, _)| p).ok_or_else(|| lost(a))?;
        let near = match solidcore_ops::curve::closest_point_over(eb.parameters(), eb.interval, p.into(), 0.1 * tol) {
            Err(e) if crate::body::ops_stopped(&e) => return Err(crate::body::ops_failure("intersection curve", e)),
            near => near.ok().flatten(),
        };
        let Some(near) = near.filter(|near| Vec3::from(near.point).dist(p) <= tol) else { continue };
        for over in [[from, near.parameter], [near.parameter, to]] {
            // Longer than the two ends' own room, so more than an end on an end.
            let reaches = [0.5f64, 1.0, 0.0].iter().any(|share| cb.at(over, *share).is_some_and(|(q, _)| q.dist(p) > 8.0 * tol));
            if over[0] < over[1] && reaches && part_lies_on(y, b, Some(over), x, &[a], tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// How long edge `edge` of `body` is.
fn length_of(body: &Body, edge: usize) -> Result<f64> {
    let e = body.record().edges.get(edge).ok_or_else(|| lost(edge))?;
    solidcore_ops::curve::arc_length(e.parameters(), Some(e.interval)).map_err(|e| crate::body::ops_failure("intersection curve", e))
}

/// The box of the edges of face `face` of `body`, those of its holes too: a hole, a notch or a gap in it
/// lies between them. `None` where one has no proved box ([`edge_box`]).
fn edges_bounds(body: &Body, face: usize) -> Option<Aabb3> {
    let record = body.record();
    let mut bounds = Aabb3::EMPTY;
    for l in &record.faces.get(face)?.loops {
        let Loop::Edges { edges } = l else { continue };
        for used in edges {
            bounds = bounds.union(&edge_box(record.edges.get(used.edge as usize)?)?);
        }
    }
    Some(bounds)
}

/// The box of edge `edge` of `body` ([`edge_box`]).
fn boxed(body: &Body, edge: usize) -> Option<Aabb3> {
    body.record().edges.get(edge).and_then(edge_box)
}

/// Whether `p` may lie within `touch` of an edge held by the box `hold`: no only where the box is proved
/// to be farther off. Twice the tolerance, room for rounding, as in [`part_lies_on`]. Asked first, as the
/// distance itself is a solve on a copy of the whole body.
fn may_touch(hold: Option<Aabb3>, p: Vec3, touch: f64) -> bool {
    hold.is_none_or(|hold| hold.inflated(2.0 * touch).meets(&[p].into_iter().collect()))
}

/// How far `p`, a point of the curve's edge `of`, is from the nearest of the edges `edges` of `body`.
fn off_edges(p: Vec3, body: &Body, edges: &[usize], of: usize) -> Result<f64> {
    #[cfg(test)]
    SOLVED.with(|n| n.set(n.get() + 1));
    Ok(crate::distance::point_closest(p, body, Members::Edges(edges))?.ok_or_else(|| lost(of))?.distance)
}

#[cfg(test)]
thread_local! {
    /// How many distances to edges [`off_edges`] solved on this thread.
    pub(crate) static SOLVED: Cell<usize> = const { Cell::new(0) };
    /// The sides and the length of each continuation [`Past::search`] built on this thread.
    pub(crate) static BUILT: RefCell<Vec<([Vec<Vec3>; 2], f64)>> = const { RefCell::new(Vec::new()) };
}

/// Whether an end of an edge of `met` lies on a far edge of a surface as `shown`.
fn touches_far_edge(met: &Met, shown: &Shown) -> Result<bool> {
    if shown.far.is_empty() {
        return Ok(false);
    }
    let (record, touch) = (met.cut.record(), touch_of(&shown.body).max(touch_of(&met.cut)));
    let far: Vec<(usize, Option<Aabb3>)> = shown.far.iter().map(|&e| (e, boxed(&shown.body, e))).collect();
    let mut asked = BTreeSet::new();
    for &edge in &met.edges {
        for v in record.edges.get(edge).ok_or_else(|| lost(edge))?.vertices {
            // Two edges of the curve share a vertex where it goes on.
            if !asked.insert(v) {
                continue;
            }
            let p = record.vertices.get(v as usize).map(|v| Vec3::from(v.point)).ok_or_else(|| lost(edge))?;
            let near: Vec<usize> = far.iter().filter(|(_, hold)| may_touch(*hold, p, touch)).map(|(e, _)| *e).collect();
            if !near.is_empty() && off_edges(p, &shown.body, &near, edge)? <= touch {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether edge `edge` of `cut` lies on an edge of `known`, all along.
fn covered(cut: &Body, edge: usize, known: &[Met], tol: f64) -> Result<bool> {
    for met in known {
        if lies_on(cut, edge, &met.cut, &met.edges, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn curve_of(e: &Edge) -> Result<ExactCurve> {
    ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("intersection curve: an edge's curve: {err}")))
}

fn lost(edge: usize) -> KernelError {
    KernelError::Failed(format!("intersection curve: edge {edge} can't be read"))
}

#[cfg(test)]
mod tests {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};

    use super::*;

    /// A side that couldn't be continued is told, unless what was found was reached by continuing it after
    /// all (alone it may be refused where with a side of the other it is not).
    #[test]
    fn a_refused_side_is_told_unless_it_was_continued_after_all() {
        let sheet = |plane: Plane, corners: [[f64; 2]; 4]| {
            let outer = Loop2::polygon(&corners.map(|c| Vec2::new(c[0], c[1])));
            crate::patch_region(&plane, &Region2 { outer, holes: Vec::new() }).unwrap()
        };
        let floor = sheet(Plane::XY, [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]]);
        let wall = sheet(Plane::YZ, [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]]);
        let side = Vec3::new(5.0, 0.0, 0.0);
        for (refused, grown, told) in [(false, false, false), (true, false, true), (true, true, false)] {
            let mut past = Past::new([&floor, &wall]).unwrap();
            past.keep(met(&floor, None, &wall, None).unwrap(), &Rc::new([Vec::new(), Vec::new()])).unwrap();
            if refused {
                past.refused.push(alone(0, vec![side]));
            }
            if grown {
                past.grown[0].push(side);
            }
            let drawn = past.drawn(1e-3).unwrap();
            assert_eq!((drawn.edges.len(), drawn.cut_short), (1, told));
        }
    }
}
