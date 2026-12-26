//! Not upstream: how far a cut along a line on a face has to be carried on for it to divide the
//! face beside the line, and nowhere else.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`dividing_cut`], [`Cut`], [`CutLine`] | none |
//!
//! **The cut.** The line is one that free edges of other sheets stand on ([`super::foot_lines`]).
//! The face is cut with the sheet the line sweeps along a direction, carried straight on from both
//! its ends. It can stop in a gap of the face (a hole, the space between two legs of a U) or run
//! past the whole of it.
//!
//! **What is looked at.** Seen along the direction, the line and its two runs are one path over the
//! face. The face's sides cut the path into stretches; the middle of each tells whether the
//! stretch is on the face, off it, or along one of its sides. A stretch on the face is a chord: it
//! joins two places, and a place is the side loop the path crosses there, or an end of the line
//! that lies inside the face. A gap is a stretch of a run that is off the face.
//!
//! **What divides.** A cut divides a face along a chord where the chord lies on a ring of chords and
//! loops, and leaves a slit along one that does not (Euler's formula for the graph whose nodes are
//! the loops). So of the pairs of stops, one in each run, the cut is the one with the fewest chords
//! for which
//!
//! - each chord of the line lies on a ring: the face is divided all along the line;
//! - the chords of the runs make no ring among themselves: every piece has part of the line on its
//!   outline, and none is cut off where nothing stands.
//!
//! No such pair, no cut: the line crosses a gap whose sides belong to one loop (a hole like a C)
//! and would cut the tongue inside it off.
//!
//! **A face that goes round.** A tube's face leaves the sheet of a line on one side of it without a
//! side being crossed: it turns away and comes back on the other side. Where a run ends so and no
//! nearer stop does, only a sheet swept through both sides divides the face ([`Cut::Round`]).
//!
//! The chords come from the middles of stretches, so this is a plan, not a proof: the caller checks
//! the pieces it gets.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::query::QueryFailure;
use crate::intersect::api_intersectors::{curve_contacts, curve_plane_parameters};
use crate::kernel::Kernel;
use crate::query::api_queries::{
    face_bounding_box, face_get_boundary_loops, faces_closest_distances_within,
};
use crate::query::face_surface::face_line_hits;
use crate::query::foot_lines::on_an_edge;
use crate::topology::{edge, vertex, Brep, BrepId, EdgeId, FaceId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::dividing_cut";

/// Where the rest of a run past the last side it crosses is looked at, as fractions of what is left
/// of the face's box: near that side, where a face that ends there is off, and farther on.
const PAST: [f64; 3] = [0.015_625, 0.125, 0.5];

/// A line on a face to cut the face along.
#[derive(Clone, Copy, Debug)]
pub struct CutLine<'a> {
    /// The edges it is made of end to end, each with whether it runs along the edge's curve.
    pub edges: &'a [(EdgeId, bool)],
    /// Where the cut is carried on from before the line and after it, each with the direction out.
    pub ends: [(Point3, Vec3); 2],
    /// The direction the line is swept along to cut.
    pub dir: Vec3,
    /// How far the sheet reaches along `dir` from the line, where it is held to the side of the
    /// face the line is on.
    pub span: Option<[f64; 2]>,
}

/// The cut that divides a face along a line ([`dividing_cut`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cut {
    /// The line carried on by so much before it and after it, measured square to the sweep; `None`
    /// past the whole face.
    To([Option<f64>; 2]),
    /// The line's sheet swept through every side of the face and carried on past it both ways.
    Round,
    /// None divides the face beside the line and nowhere else.
    Nowhere,
}

/// The cut that divides `face` along `line` (the module's rule). `reach` is the distance the line is
/// on the face within. Missing UV trims may be created on `brep`, as a face classification does.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `reach` that is not finite and at least zero; a direction
/// of no length; an end that runs along `dir`; a dangling id; an edge the kernel can't cross with
/// a plane or the line; those of the face's line intersection; a cancellation.
pub fn dividing_cut(
    k: &mut Kernel,
    brep: &mut Brep,
    face: FaceId,
    line: &CutLine,
    reach: f64,
) -> Result<Cut> {
    if !reach.is_finite() || reach < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let dir = line.dir.unitize()?;
    let sides = Sides::of(brep, face, reach)?;
    let foot = foot(k, brep, face, &sides, line.edges, reach)?;
    if foot.closed {
        let mut graph = Graph::over(foot.places.iter());
        let (chords, _) = foot_chords(&mut graph, &foot);
        let divides = !chords.is_empty() && all_on_rings(&graph, &chords, &[]);
        return Ok(if divides {
            Cut::To([None; 2])
        } else {
            Cut::Nowhere
        });
    }
    let [(start, back), (end, on)] = line.ends;
    let [first, last] = foot.ends;
    let before = Ray::new([first, start], back, dir, line.span)?;
    let before = run(k, brep, face, &sides, &before)?;
    let after = Ray::new([last, end], on, dir, line.span)?;
    let after = run(k, brep, face, &sides, &after)?;
    Ok(planned(foot, [&before, &after]))
}

/// What a stretch of the path is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stretch {
    On,
    Off,
    /// Along one of the face's own sides.
    Along,
}

/// The loops of the face the path meets at one place.
type Place = BTreeSet<usize>;

/// The face's side edges, each with its loop.
struct Sides {
    edges: Vec<(EdgeId, usize)>,
    /// How near two things are taken for one.
    tolerance: f64,
}

impl Sides {
    fn of(brep: &Brep, face: FaceId, reach: f64) -> Result<Self> {
        let loops = face_get_boundary_loops(brep, face)?;
        let mut of_edge: BTreeMap<EdgeId, usize> = BTreeMap::new();
        let mut rest = loops.edges.iter();
        for (i, count) in loops.edge_counts.iter().enumerate() {
            for e in rest.by_ref().take(*count) {
                of_edge.entry(*e).or_insert(i);
            }
        }
        let mut tolerance = reach;
        for e in of_edge.keys() {
            tolerance = tolerance.max(edge::tolerance(brep, *e)?);
        }
        Ok(Self {
            edges: of_edge.into_iter().collect(),
            tolerance,
        })
    }

    fn holds(&self, k: &Kernel, brep: &Brep, p: Point3) -> Result<bool> {
        let ids: Vec<EdgeId> = self.edges.iter().map(|e| e.0).collect();
        on_an_edge(k, brep, &ids, p, self.tolerance)
    }
}

/// The line itself: `stretches` lie between consecutive `places`.
struct Foot {
    places: Vec<Place>,
    stretches: Vec<Stretch>,
    ends: [Point3; 2],
    /// Whether its end is its start.
    closed: bool,
}

fn foot(
    k: &mut Kernel,
    brep: &mut Brep,
    face: FaceId,
    sides: &Sides,
    edges: &[(EdgeId, bool)],
    reach: f64,
) -> Result<Foot> {
    let mut places: Vec<Place> = Vec::new();
    let mut stretches = Vec::new();
    let mut ends: Option<[Point3; 2]> = None;
    for &(id, forward) in edges {
        let mut met = along_edge(k, brep, face, sides, id, reach)?;
        let [mut from, mut to] = met.ends;
        if !forward {
            met.places.reverse();
            met.stretches.reverse();
            (from, to) = (to, from);
        }
        let mut here = met.places.into_iter();
        // An edge starts where the one before it ends.
        if let Some(last) = places.last_mut() {
            last.extend(here.next().unwrap_or_default());
        }
        places.extend(here);
        stretches.extend(met.stretches);
        ends = Some(ends.map_or([from, to], |[first, _]| [first, to]));
    }
    let ends = ends.ok_or_else(|| SolidError::invalid_input(OP, "a line of no edges"))?;
    let [first, last] = ends;
    Ok(Foot {
        places,
        stretches,
        ends,
        closed: first.distance(last) <= 2.0 * sides.tolerance,
    })
}

/// One edge of the line, along its curve: where it meets the face's sides, its ends among the
/// places, and the stretches between.
struct Met {
    places: Vec<Place>,
    stretches: Vec<Stretch>,
    ends: [Point3; 2],
}

fn along_edge(
    k: &mut Kernel,
    brep: &mut Brep,
    face: FaceId,
    sides: &Sides,
    id: EdgeId,
    reach: f64,
) -> Result<Met> {
    let none = || SolidError::invalid_input(OP, "an edge without a curve");
    let curve = edge::curve(brep, id)?.cloned().ok_or_else(none)?;
    let interval = edge::interval(brep, id)?;
    let mut cuts = vec![(interval.min(), None), (interval.max(), None)];
    for &(side, on) in &sides.edges {
        k.check_cancelled(OP)?;
        let Some(other) = edge::curve(brep, side)? else {
            continue;
        };
        let along = edge::interval(brep, side)?;
        let met = curve_contacts(k, &curve, &interval, other, &along, sides.tolerance)?;
        let points = met.points.iter().chain(met.stretches.iter().flatten());
        cuts.extend(points.map(|p| (p.0, Some(on))));
    }
    cuts.retain(|c| (interval.min()..=interval.max()).contains(&c.0));
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let same = 2.0 * sides.tolerance;
    let mut places: Vec<Place> = Vec::new();
    let mut middles: Vec<Point3> = Vec::new();
    let mut last: Option<(f64, Point3)> = None;
    for (t, on) in cuts {
        let at = curve.evaluate_point(k, t)?;
        let mut goes_on = false;
        if let Some((before, from)) = last {
            let middle = curve.evaluate_point(k, 0.5 * (before + t))?;
            // The two ends of a closed edge are one point, and not one place along it.
            goes_on = from.distance(at) <= same && from.distance(middle) <= same;
            if !goes_on {
                middles.push(middle);
            }
        }
        match places.last_mut().filter(|_| goes_on) {
            Some(place) => place.extend(on),
            None => places.push(on.into_iter().collect()),
        }
        last = Some((t, at));
    }
    let id = BrepId::from_index(0);
    let rows = faces_closest_distances_within(k, brep, id, &[face], &middles, reach)?;
    let mut stretches = Vec::new();
    for (p, d) in middles.iter().zip(rows.iter().flatten()) {
        stretches.push(if d.is_none_or(|d| d > reach) {
            Stretch::Off
        } else if sides.holds(k, brep, *p)? {
            Stretch::Along
        } else {
            Stretch::On
        });
    }
    Ok(Met {
        places,
        stretches,
        ends: [
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.max())?,
        ],
    })
}

/// A run's straight line, and the part of the sheet's sweep it is looked at in.
struct Ray {
    from: Point3,
    /// How far behind `from` the line itself ends: the cut's own curve is lengthened a little where
    /// the line stops just short of a side.
    behind: f64,
    dir: Vec3,
    /// Square to `dir` in the plane of the two, on the side the run goes.
    across: Vec3,
    /// How far the run goes along `dir` for each unit along `across`.
    rise: f64,
    span: Option<[f64; 2]>,
}

impl Ray {
    fn new([end, from]: [Point3; 2], out: Vec3, dir: Vec3, span: Option<[f64; 2]>) -> Result<Self> {
        let out = out.unitize()?;
        let across = (out - dir * out.dot(dir)).unitize()?;
        Ok(Self {
            from,
            behind: end.distance(from),
            dir,
            across,
            rise: out.dot(dir) / out.dot(across),
            span,
        })
    }

    fn at(&self, s: f64) -> Point3 {
        self.from + self.across * s + self.dir * (self.rise * s)
    }

    /// Whether the sheet over the run comes as far along the sweep as `p`, a point of its plane.
    fn reaches(&self, p: Point3, tolerance: f64) -> bool {
        let to = p - self.from;
        let along = to.dot(self.dir) - self.rise * to.dot(self.across);
        self.span
            .is_none_or(|[lo, hi]| lo - tolerance <= along && along <= hi + tolerance)
    }
}

/// A run of the line past one of its ends: its places outward by the distance along
/// [`Ray::across`], the first the end itself, each with the stretch after it. The last stretch is
/// what is left past the last side.
struct Run {
    path: Vec<(f64, Place, Stretch)>,
}

fn run(k: &Kernel, brep: &mut Brep, face: FaceId, sides: &Sides, ray: &Ray) -> Result<Run> {
    let normal = ray.across.cross(ray.dir);
    let mut met: Vec<(f64, usize)> = Vec::new();
    for &(e, on) in &sides.edges {
        k.check_cancelled(OP)?;
        let Some(curve) = edge::curve(brep, e)? else {
            continue;
        };
        let own = edge::tolerance(brep, e)?;
        let interval = edge::interval(brep, e)?;
        let mut points = Vec::new();
        for t in curve_plane_parameters(k, curve, &interval, ray.from, normal)? {
            points.push(curve.evaluate_point(k, t)?);
        }
        // A side that lies in the plane or ends at it is met at its ends.
        let (start, end) = edge::start_end_vertices(brep, e)?;
        for v in start.into_iter().chain(end) {
            let at = vertex::point(brep, v)?;
            if (at - ray.from).dot(normal).abs() <= own {
                points.push(at);
            }
        }
        let there = points.iter().filter(|p| ray.reaches(**p, sides.tolerance));
        met.extend(there.map(|p| ((*p - ray.from).dot(ray.across), on)));
    }
    let same = 2.0 * sides.tolerance;
    met.retain(|m| m.0 >= -same - ray.behind);
    met.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut places: Vec<(f64, Place)> = vec![(0.0, Place::new())];
    let mut last = 0.0;
    for (s, on) in met {
        let s = s.max(0.0);
        // Two sides that meet in the plane cross it at one place, not on both sides of a gap.
        match places.last_mut().filter(|_| s - last <= same) {
            Some((_, place)) => {
                place.insert(on);
            }
            None => places.push((s, Place::from([on]))),
        }
        last = s;
    }
    let bounds = face_bounding_box(k, brep, face, false)?;
    let far = [bounds.min.x, bounds.max.x]
        .into_iter()
        .flat_map(|x| [bounds.min.y, bounds.max.y].map(|y| (x, y)))
        .flat_map(|(x, y)| [bounds.min.z, bounds.max.z].map(|z| Point3::new(x, y, z)))
        .map(|p| (p - ray.from).dot(ray.across))
        .fold(last, f64::max);
    let nexts: Vec<Option<f64>> = places
        .iter()
        .skip(1)
        .map(|p| Some(p.0))
        .chain([None])
        .collect();
    let mut path = Vec::new();
    for ((s, place), next) in places.into_iter().zip(nexts) {
        let looked_at = match next {
            Some(next) => vec![0.5 * (s + next)],
            None if far - s <= same => Vec::new(),
            None => PAST.map(|share| s + share * (far - s)).to_vec(),
        };
        let mut stretch = Stretch::Off;
        for at in looked_at {
            k.check_cancelled(OP)?;
            stretch = seen(k, brep, face, sides, ray, at)?;
            if stretch != Stretch::Off {
                break;
            }
        }
        path.push((s, place, stretch));
    }
    Ok(Run { path })
}

/// What the run is `s` from its end: on the face where the sweep through it there meets the face
/// inside its sides.
fn seen(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    sides: &Sides,
    ray: &Ray,
    s: f64,
) -> Result<Stretch> {
    let mut found = Stretch::Off;
    for hit in face_line_hits(k, brep, face, ray.at(s), ray.dir)? {
        if !ray.reaches(hit.point, sides.tolerance) {
            continue;
        }
        if !sides.holds(k, brep, hit.point)? {
            return Ok(Stretch::On);
        }
        found = Stretch::Along;
    }
    Ok(found)
}

/// Nodes joined by chords. A place on a loop is that loop's node, two loops met at one place are
/// one node, and a place on none is a node of its own.
#[derive(Clone, Default)]
struct Graph {
    joined: BTreeMap<Node, Node>,
    ends: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    Loop(usize),
    End(usize),
}

type Chord = (Node, Node);

impl Graph {
    fn over<'a>(places: impl Iterator<Item = &'a Place>) -> Self {
        let mut graph = Self::default();
        for place in places {
            for (a, b) in place.iter().zip(place.iter().skip(1)) {
                graph.join((Node::Loop(*a), Node::Loop(*b)));
            }
        }
        graph
    }

    fn node(&mut self, place: &Place) -> Node {
        if let Some(on) = place.first() {
            return Node::Loop(*on);
        }
        self.ends = self.ends.saturating_add(1);
        Node::End(self.ends)
    }

    fn root(&self, mut node: Node) -> Node {
        while let Some(&next) = self.joined.get(&node) {
            node = next;
        }
        node
    }

    /// Joins the two; whether they were apart, so that the chord makes no ring.
    fn join(&mut self, (a, b): Chord) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            self.joined.insert(a, b);
        }
        a != b
    }
}

/// Whether each of `foot`'s chords lies on a ring of chords, `others` among them.
fn all_on_rings(graph: &Graph, foot: &[Chord], others: &[Chord]) -> bool {
    let mut without = graph.clone();
    for chord in others {
        without.join(*chord);
    }
    foot.iter().enumerate().all(|(i, &(a, b))| {
        let mut without = without.clone();
        for (_, chord) in foot.iter().enumerate().filter(|(j, _)| *j != i) {
            without.join(*chord);
        }
        without.root(a) == without.root(b)
    })
}

/// The chords of the line, and the nodes of its two ends.
fn foot_chords(graph: &mut Graph, foot: &Foot) -> (Vec<Chord>, [Option<Node>; 2]) {
    let nodes: Vec<Node> = foot.places.iter().map(|p| graph.node(p)).collect();
    let ends = [nodes.first().copied(), nodes.last().copied()];
    if let ([Some(first), Some(last)], true) = (ends, foot.closed) {
        graph.join((first, last));
    }
    let pairs = nodes.iter().zip(nodes.iter().skip(1));
    let chords = pairs
        .zip(&foot.stretches)
        .filter(|(_, s)| **s == Stretch::On)
        .map(|((a, b), _)| (*a, *b));
    (chords.collect(), ends)
}

/// A run's chords outward, and where it can stop: how far out, and after how many of its chords.
struct Stops {
    chords: Vec<Chord>,
    at: Vec<(Option<f64>, usize)>,
}

fn stops(graph: &mut Graph, run: &Run, end: Node) -> Stops {
    let mut out = Stops {
        chords: Vec::new(),
        at: Vec::new(),
    };
    let mut from = end;
    for (i, (s, _, stretch)) in run.path.iter().enumerate() {
        let next = run.path.get(i.saturating_add(1));
        let to = next.map(|(at, place, _)| (*at, graph.node(place)));
        if *stretch == Stretch::Off {
            let middle = to.map(|(at, _)| 0.5 * (s + at));
            out.at.push((middle, out.chords.len()));
        }
        if let Some((_, to)) = to {
            if *stretch == Stretch::On {
                out.chords.push((from, to));
            }
            from = to;
        }
    }
    out
}

/// The cut along `foot` that stops in one gap of each of `runs`, before it and after it (the
/// module's rule).
fn planned(mut foot: Foot, runs: [&Run; 2]) -> Cut {
    // An end of the line and the start of the run from it are one place.
    let [before, after] = runs.map(|r| r.path.first().map(|p| p.1.clone()).unwrap_or_default());
    if let Some(place) = foot.places.first_mut() {
        place.extend(before);
    }
    if let Some(place) = foot.places.last_mut() {
        place.extend(after);
    }
    let of_runs = runs.iter().flat_map(|r| r.path.iter().map(|p| &p.1));
    let mut graph = Graph::over(foot.places.iter().chain(of_runs));
    let (chords, ends) = foot_chords(&mut graph, &foot);
    let ([before, after], [Some(first), Some(last)]) = (runs, ends) else {
        return Cut::Nowhere;
    };
    if chords.is_empty() {
        return Cut::Nowhere;
    }
    let lefts = stops(&mut graph, before, first);
    let rights = stops(&mut graph, after, last);
    let taken = |n: usize, m: usize| -> Vec<Chord> {
        let right = rights.chords.iter().take(m);
        lefts.chords.iter().take(n).chain(right).copied().collect()
    };
    let mut best: Option<(usize, [Option<f64>; 2])> = None;
    // The farther out one stop is, the nearer the other can be: the stops too far out for one on
    // the left are too far out for the next.
    let mut near = rights.at.clone();
    for (left, n) in &lefts.at {
        let divides = |m: usize| all_on_rings(&graph, &chords, &taken(*n, m));
        if !near.last().is_some_and(|(_, m)| divides(*m)) {
            continue;
        }
        while near.iter().rev().nth(1).is_some_and(|(_, m)| divides(*m)) {
            near.pop();
        }
        let Some((right, m)) = near.last() else { break };
        let mut alone = graph.clone();
        if !taken(*n, *m).into_iter().all(|chord| alone.join(chord)) {
            continue;
        }
        let count = n.saturating_add(*m);
        if best.is_none_or(|(least, _)| count < least) {
            best = Some((count, [*left, *right]));
        }
    }
    let round = |r: &&Run| r.path.last().is_some_and(|p| p.2 != Stretch::Off);
    match best {
        Some((_, stops)) => Cut::To(stops),
        None if runs.iter().any(round) => Cut::Round,
        None => Cut::Nowhere,
    }
}
