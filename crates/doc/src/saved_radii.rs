//! The size a reduced round was saved with. A fillet with `fit: reduce` gets the largest radius
//! that builds, which is this version's to find: another version may build a larger one. A design
//! another version saved holds the radii it used in its model cache, with the bodies it rounded.
//! Reading the file puts both on the fillet ([`Document::keep_saved_radii`]): each edge's radius
//! and the shape of the edge, of the faces beside it and of every other face a round of the
//! radius asked for could reach. While the fillet rounds edges of that same shape it keeps those
//! radii, so what was made on it after still fits, whatever this version could build. Where the shape is another (an earlier step or a parameter changed it, or
//! another configuration row is active) the radius is solved for as a new fillet's is, and the
//! shape coming back brings the saved radii back.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::{self as kernel, Body};
use solidcraft_values::Vec3;

use crate::expr::Kind;
use crate::{Document, FeatureKind, FilletFit, FilletStyle};

/// The least radius a saved size is taken at (mm).
const LEAST: f64 = 1e-6;
/// How far apart two lengths (mm) of one shape may be: half of the 1e-5 mm the kernels resolve, as
/// near as two of them put one curve they each fitted (an edge where a round meets a slanted wall
/// came out 2.6e-6 mm from where 0.69.0 had it).
const SAME: f64 = 5e-6;
/// And two cosines.
const SAME_TURN: f64 = 1e-6;
/// And how far apart relative to their size: a face's area is held to this part of itself.
const SAME_PART: f64 = 1e-8;
/// How far an edge may be from its saved place and still be there (mm).
const IN_PLACE: f64 = 1e-5;
/// How many shapes a fillet's radii are kept for: one is added each time another version opens a
/// design saved with another shape of the round (another row active). The oldest go first.
const MOST: usize = 16;

/// The radii a reduced fillet was saved with, and what it rounded then.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedRadii {
    /// The radius the fillet asked for then (mm).
    pub asked: f64,
    /// Each edge it rounded.
    pub edges: Vec<SavedRound>,
}

/// One edge a reduced fillet was saved with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedRound {
    /// The radius it got (mm).
    pub radius: f64,
    /// The middle of the edge by its length: which of two edges of the same shape this is.
    pub at: [f64; 3],
    pub shape: RoundedShape,
}

/// An edge a fillet rounds now.
pub(crate) struct NowRound {
    /// Its middle.
    pub at: Vec3,
    /// Its shape, where it could be read.
    pub shape: Option<RoundedShape>,
    /// The radius it got (mm).
    pub radius: f64,
}

/// The shape of a rounded edge and the faces near it, wherever they lie: a round moved with its
/// body is the same round.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoundedShape {
    /// From the edge's middle to its two ends (mm), the nearer first.
    pub ends: [f64; 2],
    /// The cosine of the angle between the normals of the two faces beside it, at its middle.
    pub turn: f64,
    /// The faces beside the edge, and those a round of the radius asked for could reach.
    pub faces: Vec<NearFace>,
}

/// A face near a rounded edge, measured from the edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NearFace {
    /// How far it is from the edge (mm): 0 for one beside it, and where the edge is so sharp that
    /// a round reaches every face, which are then not told apart by it.
    pub away: f64,
    /// Its area (mm²).
    pub area: f64,
    /// Its centroid: from the edge's middle and its two ends (mm, as `ends` has them).
    pub centre: [f64; 3],
    /// And from the edge's middle along the normals of the two faces beside it (mm).
    pub along: [f64; 2],
    /// How many edges bound it, and how far their middles are from the rounded edge's (mm): the
    /// mean, and the root of the mean square.
    pub rim: (usize, f64, f64),
    /// The mean square of how far those are along the two normals (mm²).
    pub spread: [f64; 2],
    /// Its boundary, measured along it. Kernels end its edges at seams of their own, so it is told
    /// by this and not by `rim` and `spread`, but for a face saved without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Outline>,
}

/// The boundary of a face near a rounded edge, wherever its edges end.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outline {
    /// How many faces are beside it.
    pub beside: usize,
    /// How long it is (mm).
    pub length: f64,
    /// How far it is from the rounded edge's middle, and along the normals of the two faces beside
    /// that edge: each the root of the mean square over its length (mm).
    pub away: f64,
    pub along: [f64; 2],
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME + SAME_PART * a.abs().max(b.abs())
}

/// Whether the pairs are near, `b`'s taken the other way round for `swapped`.
fn near_pair([a0, a1]: [f64; 2], [b0, b1]: [f64; 2], swapped: bool) -> bool {
    if swapped { near(a0, b1) && near(a1, b0) } else { near(a0, b0) && near(a1, b1) }
}

impl NearFace {
    /// Whether the two are one face, `other` told with its edge's ends or the faces beside it the
    /// other way round.
    fn same(&self, other: &Self, ends_swapped: bool, faces_swapped: bool) -> bool {
        let ([m0, a0, b0], [m1, a1, b1]) = (self.centre, other.centre);
        let bounds = match (&self.outline, &other.outline) {
            (Some(a), Some(b)) => {
                // Each of its edges may be off by as much as one length is: the rim of a round wall that a
                // tunnel leaves, five edges, two of them fitted, came out 8.3e-6 mm longer than 0.69.0 had it.
                #[allow(clippy::cast_precision_loss)]
                let edges = a.beside.max(1) as f64;
                a.beside == b.beside
                    && (a.length - b.length).abs() <= edges * SAME + SAME_PART * a.length.max(b.length)
                    && near(a.away, b.away)
                    && near_pair(a.along, b.along, faces_swapped)
            }
            _ => {
                self.rim.0 == other.rim.0
                    && near(self.rim.1, other.rim.1)
                    && near(self.rim.2, other.rim.2)
                    && near_pair(self.spread, other.spread, faces_swapped)
            }
        };
        bounds
            && near(self.away, other.away)
            && near(self.area, other.area)
            && near(m0, m1)
            && near_pair([a0, b0], [a1, b1], ends_swapped)
            && near_pair(self.along, other.along, faces_swapped)
    }

    fn numbers(&self) -> impl Iterator<Item = f64> + '_ {
        let outline = self.outline.iter().flat_map(|o| [o.length, o.away, o.along[0], o.along[1]]);
        [self.away, self.area, self.rim.1, self.rim.2].into_iter().chain(self.centre).chain(self.along).chain(self.spread).chain(outline)
    }
}

impl RoundedShape {
    fn same(&self, other: &Self) -> bool {
        self.faces.len() == other.faces.len()
            && (self.turn - other.turn).abs() <= SAME_TURN
            && [(false, false), (false, true), (true, false), (true, true)].into_iter().any(|(ends_swapped, faces_swapped)| {
                let mut free: Vec<&NearFace> = other.faces.iter().collect();
                near_pair(self.ends, other.ends, ends_swapped)
                    && self.faces.iter().all(|f| {
                        let found = free.iter().position(|g| f.same(g, ends_swapped, faces_swapped));
                        found.map(|i| free.swap_remove(i)).is_some()
                    })
            })
    }

    /// Whether every number is one: JSON has no other, and a file can hold anything.
    fn sound(&self) -> bool {
        let faces = self.faces.iter().flat_map(NearFace::numbers);
        !self.faces.is_empty() && self.ends.iter().copied().chain([self.turn]).chain(faces).all(f64::is_finite)
    }
}

/// How far from an edge a round of radius `asked` on it can reach, where the normals of the faces
/// beside it have the cosine `turn`: its rails are `asked` times the tangent of half that angle
/// away. A little is added, so that a face exactly that far is not taken by its rounding.
/// `None` where the edge is so sharp that the round reaches anywhere.
fn reach(asked: f64, turn: f64) -> Option<f64> {
    // The tangent of half the angle is 1 at the cosine 0 and 2 at -0.6.
    let times = if turn > -1e-6 {
        1.0
    } else if turn > -0.6 {
        2.0
    } else {
        return None;
    };
    Some(1.013 * times * asked)
}

/// The middle and the shape of each edge of `body` that `picks` take, in their order, for a round
/// of radius `asked`; `None` where one of them cannot be read. A stopped evaluation passes up.
pub(crate) fn rounded_shapes(body: &Body, picks: &[Vec3], asked: f64) -> crate::Result<Option<Vec<(Vec3, RoundedShape)>>> {
    match read_shapes(body, picks, asked) {
        Ok(shapes) => Ok(shapes),
        Err(e) if kernel::watch::cancelled() || crate::progress::cancelled() => Err(e.into()),
        Err(e) => {
            log::info!("the shape of a rounded edge cannot be read: {e}");
            Ok(None)
        }
    }
}

/// `body` as its rounds are told by: one kernel splits a round wall, and the edges round it, at a
/// seam where another leaves them whole.
fn without_seams(body: &Body) -> Body {
    kernel::one_face_per_surface(body).unwrap_or_else(|_| body.clone())
}

/// Edge `edge` of `body` with the edges that run on from it on its circle between the same faces,
/// from end to end. Healing leaves the arcs of one circle apart where they meet at the place its
/// parameter starts, so a boss's foot that solidcore parted at the wall's seam is still two edges.
/// An edge that is no arc is alone, and so is one of a ring, which has no ends to go by.
fn run_of(body: &Body, edge: usize) -> Vec<usize> {
    let topology = body.topology();
    let (Some(mut ends), Ok(own)) = (topology.edge_vertices(edge), kernel::datum::edge_circle(body, edge)) else { return vec![edge] };
    let sorted = |e: usize| {
        let mut faces = topology.edge_faces(e);
        faces.sort_unstable();
        faces
    };
    let beside = sorted(edge);
    let Some(&face) = beside.first() else { return vec![edge] };
    let around: BTreeSet<usize> =
        topology.face_edge_loops(face).into_iter().flatten().flatten().filter_map(|(e, _)| usize::try_from(e).ok()).collect();
    let on_it = |e: usize| {
        kernel::datum::edge_circle(body, e).is_ok_and(|(centre, axis, radius)| {
            near(radius, own.2) && centre.dist(own.0) <= IN_PLACE && axis.dist(own.1).min(axis.dist(-own.1)) <= SAME_TURN
        })
    };
    let mut run = std::collections::VecDeque::from([edge]);
    for last in [true, false] {
        loop {
            let [start, end] = ends;
            if start == end {
                return vec![edge];
            }
            let from = if last { end } else { start };
            let next = around.iter().copied().filter(|e| !run.contains(e)).find_map(|e| {
                let [a, b] = topology.edge_vertices(e)?;
                let far = if a == from { b } else { a };
                ((a == from || b == from) && a != b && sorted(e) == beside && on_it(e)).then_some((e, far))
            });
            let Some((e, far)) = next else { break };
            if last {
                run.push_back(e);
                ends = [start, far];
            } else {
                run.push_front(e);
                ends = [far, end];
            }
        }
    }
    run.into()
}

/// The point halfway along the edges `run` ([`run_of`]) by their length, and the run's two ends.
fn middle_and_ends(body: &Body, run: &[usize]) -> kernel::Result<Option<[Vec3; 3]>> {
    let query = kernel::query::Query::of(body);
    let ends = |e: usize| {
        let [t0, t1] = query.edge_interval(e)?;
        Some([query.edge_at(e, t0)?.0, query.edge_at(e, t1)?.0])
    };
    if let [edge] = run {
        let (Some(at), Some([a, b])) = (halfway(body, *edge)?, ends(*edge)) else { return Ok(None) };
        return Ok(Some([at, a, b]));
    }
    let topology = body.topology();
    // Each edge as the run goes along it: its curve's interval, the other way round where it runs
    // against the run, and its length.
    let pieces = || {
        let mut pieces = Vec::with_capacity(run.len());
        let (first, second) = (topology.edge_vertices(*run.first()?)?, topology.edge_vertices(*run.get(1)?)?);
        let mut from = if second.contains(&first[1]) { first[0] } else { first[1] };
        for &e in run {
            let ([start, end], [t0, t1]) = (topology.edge_vertices(e)?, query.edge_interval(e)?);
            let (curve, interval) = body.edge_exact(e)?;
            let (length, _) = kernel::curves::length_and_midpoint(&curve, Some(interval))?;
            let forward = start == from;
            from = if forward { end } else { start };
            pieces.push((e, if forward { [t0, t1] } else { [t1, t0] }, length));
        }
        Some(pieces)
    };
    let Some(pieces) = pieces() else { return Ok(None) };
    let mut left = pieces.iter().map(|(.., length)| length).sum::<f64>() / 2.0;
    let point = |e: usize, t: f64| query.edge_at(e, t).map(|(p, _)| p);
    let mut at = None;
    for &(e, [t0, t1], length) in &pieces {
        if left <= length {
            // An arc's length goes evenly with its parameter.
            at = point(e, t0 + (t1 - t0) * (left / length));
            break;
        }
        left -= length;
    }
    let a = pieces.first().and_then(|(e, [t, _], _)| point(*e, *t));
    let b = pieces.last().and_then(|(e, [_, t], _)| point(*e, *t));
    Ok(at.zip(a).zip(b).map(|((at, a), b)| [at, a, b]))
}

/// How many edges of `body` `picks` take, the pieces a seam parts one into counted once.
pub(crate) fn edges_rounded(body: &Body, picks: &[Vec3]) -> usize {
    if body.is_mesh() {
        return picks.len();
    }
    let body = without_seams(body);
    kernel::blend_edges(&body, picks)
        .map_or(picks.len(), |edges| edges.into_iter().map(|e| run_of(&body, e).into_iter().min()).collect::<BTreeSet<_>>().len())
}

fn read_shapes(body: &Body, picks: &[Vec3], asked: f64) -> kernel::Result<Option<Vec<(Vec3, RoundedShape)>>> {
    if body.is_mesh() {
        return Ok(None);
    }
    let joined = without_seams(body);
    let body = &joined;
    let edges = kernel::blend_edges(body, picks)?;
    let topology = body.topology();
    let Some(boxes) = body.face_boxes() else { return Ok(None) };
    let mut shapes = Vec::with_capacity(edges.len());
    // Each face is measured once, however many of the edges it is near.
    let mut measured: BTreeMap<usize, FaceFacts> = BTreeMap::new();
    for &edge in &edges {
        let run = run_of(body, edge);
        let Some([at, a, b]) = middle_and_ends(body, &run)? else { return Ok(None) };
        let (a, b) = if at.dist(b) < at.dist(a) { (b, a) } else { (a, b) };
        let mut beside = topology.edge_faces(edge);
        beside.dedup();
        let mut normals = Vec::with_capacity(beside.len());
        for &face in &beside {
            let Some(normal) = body.face_normal_at(face, at)? else { return Ok(None) };
            normals.push(normal);
        }
        let (Some(&first), Some(&second)) = (normals.first(), normals.last()) else { return Ok(None) };
        let turn = solidcraft_math::vector::dot(first.into(), second.into());
        // The faces near enough: by their boxes first, against the box both faces beside the edge
        // share, which holds the edge; then by their distance to the edge itself.
        let edge_box = beside.iter().filter_map(|f| boxes.get(*f).copied()).reduce(|a, b| a.intersection(&b));
        let (Some(edge_box), reach) = (edge_box, reach(asked, turn)) else { return Ok(None) };
        let mut faces = Vec::new();
        for (face, face_box) in boxes.iter().enumerate() {
            let away = match reach {
                Some(_) if beside.contains(&face) => 0.0,
                Some(r) if face_box.distance_to_box(&edge_box) > r => continue,
                Some(r) => {
                    let mut away = f64::INFINITY;
                    for &piece in &run {
                        let Some(closest) = body.closest_to_edge_of(&[face], &[], body, piece)? else { return Ok(None) };
                        away = away.min(closest.distance);
                    }
                    if away > r {
                        continue;
                    }
                    away
                }
                // Every face counts, so its distance decides nothing: it is not measured, which
                // on a body of many faces takes longer than the rest together.
                None => 0.0,
            };
            if let std::collections::btree_map::Entry::Vacant(e) = measured.entry(face) {
                let Some(found) = face_facts(body, face)? else { return Ok(None) };
                e.insert(found);
            }
            let Some(facts) = measured.get(&face) else { return Ok(None) };
            faces.push(near_face(facts, away, [at, a, b], [first, second]));
        }
        let shape = RoundedShape { ends: [at.dist(a), at.dist(b)], turn, faces };
        if !shape.sound() || !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite()) {
            return Ok(None);
        }
        shapes.push((at, shape));
    }
    Ok(Some(shapes))
}

/// The point halfway along edge `edge` by its length. The middle of its parameter interval is another
/// point where the kernel that saved a body wrote the same curve otherwise (an ellipse as a spline).
fn halfway(body: &Body, edge: usize) -> kernel::Result<Option<Vec3>> {
    let by_length = body.edge_exact(edge).and_then(|(curve, interval)| kernel::curves::length_and_midpoint(&curve, Some(interval)));
    match by_length {
        Some((_, [x, y, z])) => Ok(Some(Vec3::new(x, y, z))),
        None => kernel::edge_middle(body, edge),
    }
}

/// What a face is measured by, whichever edge it is near.
struct FaceFacts {
    area: f64,
    centre: Vec3,
    /// The middles of the edges around it.
    rim: Vec<Vec3>,
    /// How many faces are beside it.
    beside: usize,
    /// Points along its boundary, each with the length it stands for (mm).
    outline: Vec<(Vec3, f64)>,
}

/// The points and weights of Gauss's rule of five points over 0 to 1.
const GAUSS: [(f64, f64); 5] = [
    (0.046_910_077_030_668_0, 0.118_463_442_528_094_54),
    (0.230_765_344_947_158_45, 0.239_314_335_249_683_23),
    (0.5, 0.284_444_444_444_444_44),
    (0.769_234_655_052_841_5, 0.239_314_335_249_683_23),
    (0.953_089_922_969_332, 0.118_463_442_528_094_54),
];
/// How many stretches of an edge that rule is taken over.
const STRETCHES: u32 = 16;

fn face_facts(body: &Body, face: usize) -> kernel::Result<Option<FaceFacts>> {
    let Some((area, centre)) = body.face_centroid(face)? else { return Ok(None) };
    let query = kernel::query::Query::of(body);
    let (mut rim, mut beside, mut outline) = (Vec::new(), BTreeSet::new(), Vec::new());
    for (e, _) in body.topology().face_edge_loops(face).into_iter().flatten().flatten() {
        let Ok(e) = usize::try_from(e) else { return Ok(None) };
        let Some(middle) = halfway(body, e)? else { return Ok(None) };
        rim.push(middle);
        let sides = query.edge_faces(e);
        // A seam bounds nothing: another kernel has it elsewhere, or not at all.
        if sides.len() > 1 && sides.iter().all(|f| *f == face) {
            continue;
        }
        beside.extend(sides.into_iter().filter(|f| *f != face));
        let Some([t0, t1]) = query.edge_interval(e) else { return Ok(None) };
        let step = (t1 - t0) / f64::from(STRETCHES);
        for (k, (t, weight)) in (0..STRETCHES).flat_map(|k| GAUSS.map(|g| (k, g))) {
            let Some((p, along)) = query.edge_at(e, t0 + step * (f64::from(k) + t)) else { return Ok(None) };
            outline.push((p, along.len() * step * weight));
        }
    }
    Ok(Some(FaceFacts { area, centre, rim, beside: beside.len(), outline }))
}

/// The face with these `facts`, `away` from an edge with this middle and these ends (`from`),
/// beside faces with these `normals`.
fn near_face(facts: &FaceFacts, away: f64, from: [Vec3; 3], normals: [Vec3; 2]) -> NearFace {
    let [at, ..] = from;
    let along = |p: Vec3| normals.map(|n| solidcraft_math::vector::dot((p - at).into(), n.into()));
    let (mut sum, mut squares, mut spread) = (0.0, 0.0, [0.0; 2]);
    for &middle in &facts.rim {
        let (d, [u, v]) = (at.dist(middle), along(middle));
        sum += d;
        squares += d * d;
        spread = [spread[0] + u * u, spread[1] + v * v];
    }
    #[allow(clippy::cast_precision_loss)]
    let count = facts.rim.len().max(1) as f64;
    let length: f64 = facts.outline.iter().map(|(_, of)| of).sum();
    // (a whole ball or ring has no boundary)
    let over = if length > 0.0 { length } else { 1.0 };
    let mean = |what: &dyn Fn(Vec3) -> f64| {
        let sum: f64 = facts.outline.iter().map(|(p, of)| what(*p) * what(*p) * of).sum();
        (sum / over).sqrt()
    };
    let outline = Outline { beside: facts.beside, length, away: mean(&|p| at.dist(p)), along: [mean(&|p| along(p)[0]), mean(&|p| along(p)[1])] };
    NearFace {
        away,
        area: facts.area,
        centre: from.map(|p| p.dist(facts.centre)),
        along: along(facts.centre),
        rim: (facts.rim.len(), sum / count, (squares / count).sqrt()),
        spread: spread.map(|s| s / count),
        outline: Some(outline),
    }
}

/// Whether two rounds with these middles and shapes are on one edge: solidcore ends an edge where a
/// seam meets it, and rounds the pieces one by one, where scx has the whole edge. Both are measured
/// on the body without seams ([`without_seams`], [`run_of`]), so the pieces have the whole edge's middle.
fn on_one_edge(a: (Vec3, &RoundedShape), b: (Vec3, &RoundedShape)) -> bool {
    a.0.dist(b.0) <= IN_PLACE && a.1.same(b.1)
}

impl SavedRadii {
    /// `edges` for a fillet asking for `asked`; `None` unless they are sizes a reduced round can
    /// have, at least one of them reduced.
    fn new(asked: f64, edges: Vec<SavedRound>) -> Option<Self> {
        let saved = SavedRadii { asked, edges };
        saved.sound().then_some(saved)
    }

    /// Whether these are sizes a reduced round can have: a file can hold anything.
    fn sound(&self) -> bool {
        self.asked.is_finite()
            && self.edges.iter().all(|e| e.radius > LEAST && e.radius <= self.asked && e.shape.sound())
            && self.edges.iter().any(|e| e.radius < self.asked)
    }

    /// The rounds, those of the pieces of one edge told once. Pieces with several radii stay apart:
    /// the whole edge has none of them.
    fn rounds(&self) -> Vec<&SavedRound> {
        let mut rounds: Vec<&SavedRound> = Vec::with_capacity(self.edges.len());
        for e in &self.edges {
            let own =
                |r: &&SavedRound| r.radius.to_bits() == e.radius.to_bits() && on_one_edge((Vec3::from(r.at), &r.shape), (Vec3::from(e.at), &e.shape));
            if !rounds.iter().any(own) {
                rounds.push(e);
            }
        }
        rounds
    }

    /// The radius of each edge of `now` (its middle and shape), where every one of them is an
    /// edge these radii were saved for, each taken once but by the pieces of one edge, which have
    /// one radius. Edges of one shape have one radius as a
    /// rule; where they have several, only an edge in the saved place has its own.
    fn radii_for(&self, now: &[(Vec3, RoundedShape)]) -> Option<Vec<f64>> {
        let mut free = self.rounds();
        let mut taken: Vec<(Vec3, &RoundedShape, f64)> = Vec::with_capacity(now.len());
        now.iter()
            .map(|(at, shape)| {
                if let Some(&(.., radius)) = taken.iter().find(|(a, s, _)| on_one_edge((*a, *s), (*at, shape))) {
                    return Some(radius);
                }
                let away = |e: &SavedRound| at.dist(Vec3::from(e.at));
                let alike: Vec<usize> = free.iter().enumerate().filter(|(_, e)| e.shape.same(shape)).map(|(i, _)| i).collect();
                let of = |i: &usize| free.get(*i).copied();
                let nearest = alike.iter().copied().filter_map(|i| Some((i, of(&i)?))).min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)))?;
                let one_radius = alike.iter().filter_map(of).all(|e| e.radius.to_bits() == nearest.1.radius.to_bits());
                let radius = (one_radius || away(nearest.1) <= IN_PLACE).then(|| free.remove(nearest.0).radius)?;
                taken.push((*at, shape, radius));
                Some(radius)
            })
            .collect()
    }

    /// The radii `saved` has for a fillet of `edges` edges in all ([`edges_rounded`]) asking for `asked`, on the body
    /// whose edges are `now`: the newest whose shape is theirs.
    pub(crate) fn held(saved: &[Self], asked: f64, edges: usize, now: &[(Vec3, RoundedShape)]) -> Option<Vec<f64>> {
        let for_it = |s: &&Self| (s.asked - asked).abs() <= 1e-9 * asked.abs() && s.sound() && s.rounds().len() == edges;
        saved.iter().rev().filter(for_it).find_map(|s| s.radii_for(now))
    }

    /// The rounds of `now` that have another radius than these: each the radius it was saved with
    /// and the one it has. A round is told by its shape, then by the nearest place; each saved one
    /// is taken once, so a round that got the shape of another is not taken for it.
    fn changes(&self, now: &[NowRound]) -> Vec<(f64, f64)> {
        let mut free = self.rounds();
        let mut pairs = Vec::with_capacity(now.len());
        let mut left = Vec::new();
        for round in now {
            let away = |e: &SavedRound| round.at.dist(Vec3::from(e.at));
            let alike = free.iter().enumerate().filter(|(_, e)| round.shape.as_ref().is_some_and(|s| e.shape.same(s)));
            match alike.min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b))).map(|(i, _)| i) {
                Some(i) => pairs.push((free.remove(i).radius, round.radius)),
                None => left.push(round),
            }
        }
        for round in left {
            let away = |e: &SavedRound| round.at.dist(Vec3::from(e.at));
            let nearest = free.iter().enumerate().min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b))).map(|(i, _)| i);
            pairs.extend(nearest.map(|i| (free.remove(i).radius, round.radius)));
        }
        pairs.retain(|(then, now)| (now - then).abs() > 1e-9 * now.abs());
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        pairs.dedup();
        pairs
    }

    /// What `saved` says of a fillet that rounds `now`: the radius asked for when it was saved,
    /// and the rounds with another radius since ([`Self::changes`], the least first). `None` where
    /// every round has a radius it was saved with. Of several, the one nearest `now`.
    pub(crate) fn changed(saved: &[Self], now: &[NowRound]) -> Option<(f64, Vec<(f64, f64)>)> {
        let told = saved.iter().rev().map(|s| (s.asked, s.changes(now)));
        told.min_by_key(|(_, changes)| changes.len()).filter(|(_, changes)| !changes.is_empty())
    }

    /// Whether `self` was saved for the same round as `other`.
    fn same_round(&self, other: &Self) -> bool {
        let now: Vec<(Vec3, RoundedShape)> = other.edges.iter().map(|e| (Vec3::from(e.at), e.shape.clone())).collect();
        self.asked.to_bits() == other.asked.to_bits() && self.rounds().len() == other.rounds().len() && self.radii_for(&now).is_some()
    }
}

/// A fillet's radii as a saved model's records hold them.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedRound {
    /// Each edge's middle and radius.
    edges: Vec<(Vec3, f64)>,
    /// The bodies of the model before the fillet, by their index in the saved model.
    before: Vec<usize>,
}

/// The rounds a saved model's records hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordedRounds {
    /// Those of the fitted fillets, by feature id.
    fitted: BTreeMap<u64, RecordedRound>,
    /// The features the model has a state for: a fillet among them that is not in `fitted` got
    /// the radius it asked for.
    built: BTreeSet<u64>,
}

/// The rounds in a saved model's records.
pub fn rounds_in_records(records: &Value) -> RecordedRounds {
    let list = |k: &str| records.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let index = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let (states, bodies) = (list("states"), list("model_bodies"));
    let mut found = RecordedRounds::default();
    let mut before: Option<&Value> = None;
    for f in list("features") {
        let state = f.get("state").and_then(index).and_then(|i| states.get(i));
        if let (Some(id), Some(now)) = (f.get("id").and_then(Value::as_u64), state) {
            found.built.insert(id);
            if let Some(round) = recorded_round(now, before, bodies, id) {
                found.fitted.insert(id, round);
            }
        }
        before = state;
    }
    found
}

/// The round of feature `id` in its state `now`; its bodies are those of the state `before` it,
/// none where the records do not have that state.
fn recorded_round(now: &Value, before: Option<&Value>, bodies: &[Value], id: u64) -> Option<RecordedRound> {
    let own = |k: &str| now.get(k)?.get(id.to_string())?.as_array();
    let radii = own("fitted")?.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()?;
    let points = own("blend_edges")?.iter().map(|p| <[f64; 3]>::deserialize(p).ok().map(Vec3::from)).collect::<Option<Vec<Vec3>>>()?;
    let held = before.and_then(|b| b.get("bodies")?.as_array()).map(Vec::as_slice).unwrap_or_default();
    let index = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let before = held.iter().filter_map(|b| index(bodies.get(index(b.get(0)?)?)?.get("body")?)).collect();
    (radii.len() == points.len()).then(|| RecordedRound { edges: points.into_iter().zip(radii).collect(), before })
}

impl RecordedRound {
    /// The least radius, where it is less than `asked`.
    fn reduced(&self, asked: f64) -> Option<f64> {
        self.edges.iter().map(|(_, r)| *r).filter(|r| *r < asked).reduce(f64::min)
    }

    /// The round as a fillet keeps it: each edge found on the body it was on, which `body` reads.
    fn saved(&self, asked: f64, body: &mut dyn FnMut(usize) -> Option<Body>) -> Option<SavedRadii> {
        let mut left = self.edges.clone();
        let mut edges = Vec::with_capacity(left.len());
        for &b in &self.before {
            if left.is_empty() {
                break;
            }
            let Some(b) = body(b).filter(|b| !b.is_mesh()) else { continue };
            left.retain(|&(at, radius)| {
                // The saved point is on the edge it was saved for. It need not be the edge's middle here:
                // a middle is taken by the curve's parameter, which the kernel that saved it had otherwise.
                let on_edge = || {
                    let edge = kernel::blend_edges(&b, &[at]).ok()?.first().copied()?;
                    kernel::edge_distance(&b, edge, at).ok().flatten().filter(|away| *away <= IN_PLACE)
                };
                let found = on_edge().and_then(|_| rounded_shapes(&b, &[at], asked).ok().flatten()).and_then(|mut s| s.pop());
                let Some((at, shape)) = found else { return true };
                edges.push(SavedRound { radius, at: [at.x, at.y, at.z], shape });
                false
            });
        }
        if left.is_empty() { SavedRadii::new(asked, edges) } else { None }
    }
}

fn reduces(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::Fillet { fit: FilletFit::Reduce, style: FilletStyle::Constant, .. })
}

/// Whether it reduces its radius to fit and keeps no saved size.
fn bare(kind: &FeatureKind) -> bool {
    reduces(kind) && matches!(kind, FeatureKind::Fillet { saved_radii, .. } if saved_radii.is_empty())
}

impl Document {
    /// The names of the fillets that reduce their radius to fit and keep no saved size.
    pub fn fillets_without_saved_radii(&self) -> Vec<&str> {
        self.features.iter().filter(|f| !f.suppressed && bare(&f.kind)).map(|f| f.name.as_str()).collect()
    }

    /// The names of the suppressed fillets that reduce their radius to fit and keep no saved size:
    /// a model saved while they were suppressed has none for them.
    pub fn suppressed_fillets_without_saved_radii(&self) -> Vec<&str> {
        self.features.iter().filter(|f| f.suppressed && bare(&f.kind)).map(|f| f.name.as_str()).collect()
    }

    /// Whether any fillet reduces its radius to fit.
    pub fn reduces_fillets(&self) -> bool {
        self.features.iter().any(|f| reduces(&f.kind))
    }

    /// Give each fillet that reduces its radius the radii in `rounds` ([`rounds_in_records`]):
    /// those it had in the model another version saved with this design, whose bodies `body` reads
    /// by their index there. A size it keeps for another shape of the round stays with it. The
    /// fillets whose saved size, or the body it was made on, is not in that model are returned,
    /// each with what is known of its size.
    pub fn keep_saved_radii(&mut self, rounds: &RecordedRounds, body: &mut dyn FnMut(usize) -> Option<Body>) -> Vec<String> {
        let mut unknown = Vec::new();
        if !self.reduces_fillets() {
            return unknown;
        }
        let vals = self.evaluation_values();
        for f in self.features.iter_mut().filter(|f| reduces(&f.kind) && !f.suppressed) {
            let FeatureKind::Fillet { radius, saved_radii, .. } = &mut f.kind else { continue };
            let Some(round) = rounds.fitted.get(&f.id) else {
                if !rounds.built.contains(&f.id) && saved_radii.is_empty() {
                    unknown.push(format!("`{}`", f.name));
                }
                continue;
            };
            let Ok(asked) = Document::eval_as_features(&vals, radius, Kind::Length) else { continue };
            let Some(least) = round.reduced(asked) else { continue };
            let Some(saved) = round.saved(asked, body) else {
                unknown.push(format!("`{}` (reduced from {} mm to {} mm then)", f.name, crate::eval::show_mm(asked), crate::eval::show_mm(least)));
                continue;
            };
            saved_radii.retain(|s| !s.same_round(&saved));
            saved_radii.push(saved);
            let over = saved_radii.len().saturating_sub(MOST);
            saved_radii.drain(..over);
        }
        unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shape(width: f64) -> RoundedShape {
        let face = |area: f64, along: [f64; 2]| NearFace {
            away: 0.0,
            area,
            centre: [area / 2.0, 6.0, 7.0],
            along,
            rim: (4, 1.0, 2.0),
            spread: [3.0, 0.0],
            outline: None,
        };
        RoundedShape { ends: [5.0, 5.0], turn: 0.0, faces: vec![face(width, [0.0, -2.0]), face(20.0, [-3.0, 0.0])] }
    }

    fn round(radius: f64, x: f64, width: f64) -> SavedRound {
        SavedRound { radius, at: [x, 0.0, 0.0], shape: shape(width) }
    }

    fn at(x: f64, width: f64) -> (Vec3, RoundedShape) {
        (Vec3::new(x, 0.0, 0.0), shape(width))
    }

    /// The records' rounds are read by feature, with the bodies of the state before; what is not
    /// a list of numbers is left out, and a state that is missing leaves no bodies.
    #[test]
    fn a_saved_models_rounds_are_read_by_feature() {
        let state = |body: usize, fitted: Value| json!({"bodies": [[body, 1]], "fitted": fitted, "blend_edges": {"9": [[1, 2, 3], [4, 5, 6]], "12": [[0, 0, 0]], "14": [[0, 0, 0]]}});
        let records = json!({
            "features": [{"id": 1, "state": 0}, {"id": 9, "state": 1}, {"id": 12, "state": 2}, {"id": 13}, {"id": 14, "state": 3}, 7],
            "states": [state(0, json!({})), state(1, json!({"9": [0.5, 1.0]})), state(1, json!({"9": [0.5, 1.0], "12": ["a"]})), state(1, json!({"14": [0.5]}))],
            "model_bodies": [{"body": 4}, {"body": 5}],
        });
        let found = rounds_in_records(&records);
        let edges = vec![(Vec3::new(1.0, 2.0, 3.0), 0.5), (Vec3::new(4.0, 5.0, 6.0), 1.0)];
        let last = RecordedRound { edges: vec![(Vec3::ZERO, 0.5)], before: Vec::new() };
        assert_eq!(found.fitted, BTreeMap::from([(9, RecordedRound { edges, before: vec![4] }), (14, last)]));
        assert_eq!(found.built, BTreeSet::from([1, 9, 12, 14]));
        assert_eq!(rounds_in_records(&json!(null)), RecordedRounds::default());
    }

    /// Saved radii go to edges of the shape they were saved for, in any order, for the radius
    /// asked then only; a file's own numbers are not trusted.
    #[test]
    fn saved_radii_are_for_the_same_shape_and_radius() {
        let small = SavedRadii::new(1.0, vec![round(0.5, 0.0, 3.0), round(1.0, 9.0, 7.0), round(0.5, 20.0, 3.0)]).unwrap();
        let large = SavedRadii::new(1.0, vec![round(0.75, 0.0, 4.0), round(1.0, 9.0, 7.0), round(0.75, 20.0, 4.0)]).unwrap();
        let saved = [small, large];
        let held = |asked: f64, now: &[(Vec3, RoundedShape)]| SavedRadii::held(&saved, asked, 3, now);
        assert_eq!(held(1.0, &[at(9.0, 7.0), at(19.0, 3.0), at(1.0, 3.0)]), Some(vec![1.0, 0.5, 0.5]), "moved, in another order");
        assert_eq!(held(1.0, &[at(0.0, 4.0)]), Some(vec![0.75]), "the other shape, one body's edges");
        assert_eq!(held(1.0, &[at(0.0, 3.0), at(9.0, 7.0), at(20.0, 4.0)]), None, "of two shapes at once");
        assert_eq!(held(1.0, &[at(0.0, 3.00001)]), None, "another width");
        assert_eq!(held(1.5, &[at(0.0, 3.0)]), None, "another radius");
        assert_eq!(SavedRadii::held(&saved, 1.0, 2, &[at(0.0, 3.0)]), None, "another number of edges");
        for radii in [&[][..], &[1.0], &[0.0, 0.5], &[-1.0], &[2.0, 0.5], &[f64::NAN, 0.5]] {
            assert_eq!(SavedRadii::new(1.0, radii.iter().map(|r| round(*r, 0.0, 3.0)).collect()), None, "{radii:?}");
        }
        let hostile = SavedRadii { asked: 1.0, edges: vec![round(5.0, 0.0, 3.0)] };
        assert_eq!(SavedRadii::held(&[hostile], 1.0, 1, &[at(0.0, 3.0)]), None);
    }

    /// What changed is told round by round: the one that got another radius, with its own.
    #[test]
    fn the_round_that_changed_is_told_with_its_own_radii() {
        let saved = [SavedRadii::new(3.0, vec![round(1.0, 0.0, 3.0), round(2.0, 50.0, 4.0)]).unwrap()];
        let now = |x: f64, width: f64, radius: f64| NowRound { at: Vec3::new(x, 0.0, 0.0), shape: Some(shape(width)), radius };
        let changed = |now: &[NowRound]| SavedRadii::changed(&saved, now);
        assert_eq!(changed(&[now(0.0, 3.0, 1.0), now(50.0, 4.0, 2.0)]), None);
        assert_eq!(changed(&[now(0.0, 3.0, 1.0), now(50.0, 5.0, 3.0)]), Some((3.0, vec![(2.0, 3.0)])));
        assert_eq!(changed(&[now(50.0, 4.0, 2.0), now(0.0, 5.0, 3.0)]), Some((3.0, vec![(1.0, 3.0)])));
        assert_eq!(changed(&[now(0.0, 5.0, 3.0), now(50.0, 6.0, 2.5)]), Some((3.0, vec![(1.0, 3.0), (2.0, 2.5)])));
        assert_eq!(changed(&[now(0.0, 5.0, 1.0), now(50.0, 6.0, 2.0)]), None, "another shape, the same size");
        assert_eq!(changed(&[now(0.0, 4.0, 2.0), now(50.0, 4.0, 2.0)]), Some((3.0, vec![(1.0, 2.0)])), "the first has the second's shape and size");
        let other = SavedRadii::new(3.0, vec![round(1.0, 0.0, 3.0), round(2.5, 50.0, 6.0)]).unwrap();
        let two = [other, saved[0].clone()];
        let rounds = [now(0.0, 5.0, 1.0), now(50.0, 7.0, 2.5)];
        assert_eq!(SavedRadii::changed(&two, &rounds), None, "a size it was saved with in another shape");
    }

    /// Two edges of one shape saved with two radii have them in their saved places only: which is
    /// which cannot be told once they moved.
    #[test]
    fn edges_of_one_shape_with_two_radii_have_them_in_place_only() {
        let saved = [SavedRadii::new(1.0, vec![round(0.5, 0.0, 3.0), round(0.25, 20.0, 3.0)]).unwrap()];
        let held = |now: &[(Vec3, RoundedShape)]| SavedRadii::held(&saved, 1.0, 2, now);
        assert_eq!(held(&[at(20.0, 3.0), at(0.0, 3.0)]), Some(vec![0.25, 0.5]));
        assert_eq!(held(&[at(20.5, 3.0), at(0.5, 3.0)]), None);
    }

    /// An edge a seam parted in two when it was saved, and rounded as two, is one edge here and
    /// keeps their radius, and the other way round. Pieces saved with two radii give it none.
    #[test]
    fn the_pieces_of_a_parted_edge_are_one_round() {
        let halves = [SavedRadii::new(1.5, vec![round(0.999, 0.0, 3.0), round(0.999, 0.0, 3.0), round(1.5, 9.0, 7.0)]).unwrap()];
        let held = |saved: &[SavedRadii], edges: usize, now: &[(Vec3, RoundedShape)]| SavedRadii::held(saved, 1.5, edges, now);
        assert_eq!(held(&halves, 2, &[at(9.0, 7.0), at(0.0, 3.0)]), Some(vec![1.5, 0.999]));
        assert_eq!(held(&halves, 2, &[at(0.0, 3.0), at(0.0, 3.0), at(9.0, 7.0)]), Some(vec![0.999, 0.999, 1.5]), "parted here too");
        assert_eq!(held(&halves, 3, &[at(0.0, 3.0), at(9.0, 7.0), at(30.0, 3.0)]), None, "an edge more");
        let whole = [SavedRadii::new(1.5, vec![round(0.999, 0.0, 3.0)]).unwrap()];
        assert_eq!(held(&whole, 1, &[at(0.0, 3.0), at(0.0, 3.0)]), Some(vec![0.999, 0.999]), "parted here only");
        let two = [SavedRadii::new(1.5, vec![round(0.999, 0.0, 3.0), round(0.5, 0.0, 3.0)]).unwrap()];
        assert_eq!(held(&two, 1, &[at(0.0, 3.0)]), None, "two radii on one edge");
        let now = NowRound { at: Vec3::ZERO, shape: Some(shape(3.0)), radius: 0.999 };
        let there = NowRound { at: Vec3::new(9.0, 0.0, 0.0), shape: Some(shape(7.0)), radius: 1.5 };
        assert_eq!(SavedRadii::changed(&halves, &[now, there]), None);
    }

    /// A shape told from the other end or the other face is the same one; a face mirrored to the
    /// other side of the edge is not.
    #[test]
    fn a_shape_is_the_same_told_the_other_way_round() {
        let one = shape(3.0);
        let mut other = one.clone();
        other.faces.reverse();
        for f in &mut other.faces {
            f.along.reverse();
            f.spread.reverse();
            f.centre.swap(1, 2);
        }
        assert!(one.same(&other) && other.same(&one));
        let mut mixed = one.clone();
        mixed.faces[0].along.reverse();
        assert!(!one.same(&mixed));
        let mut more = one.clone();
        more.faces.push(more.faces[0].clone());
        assert!(!one.same(&more) && !more.same(&one));
    }

    /// Where a boundary's edges end is each kernel's own, so two boundaries measured along them are
    /// compared by that; a face saved without that measure is compared by its edges, as it was.
    #[test]
    fn a_boundary_is_the_same_wherever_its_edges_end() {
        let outline = |length: f64| Outline { beside: 3, length, away: 4.0, along: [1.0, 2.0] };
        let with = |edges: usize, outline: Option<Outline>| {
            let mut told = shape(3.0);
            told.faces[0].rim.0 = edges;
            told.faces[0].outline = outline;
            told
        };
        assert!(with(4, Some(outline(9.0))).same(&with(5, Some(outline(9.0)))), "a seam ends an edge");
        assert!(with(4, Some(outline(9.0))).same(&with(4, Some(outline(9.000_012)))), "three edges, each off by less than 5e-6");
        assert!(!with(4, Some(outline(9.0))).same(&with(4, Some(outline(9.00002)))), "another boundary");
        assert!(with(4, None).same(&with(4, Some(outline(9.0)))) && !with(4, None).same(&with(5, Some(outline(9.0)))), "saved without");
    }

    /// The boundary of a 20 x 30 x 10 block's top, from the middle of its edge at y = 0: 100 mm long, the
    /// mean square of its distance (20 of 0 to 10 along x, twice 30 at 10 with 0 to 30 along y, 20 at 30
    /// with 0 to 10) is (2000/3 + 2 (3000 + 9000) + 18000 + 2000/3) / 100, and along the two normals 0
    /// and (2 x 9000 + 18000) / 100.
    #[test]
    fn a_boundary_is_measured_along_its_edges() {
        let block = kernel::box_solid(Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 30.0, 10.0)).unwrap();
        let shapes = rounded_shapes(&block, &[Vec3::new(0.0, 0.0, 10.0)], 1.0).unwrap().unwrap();
        let top = shapes[0].1.faces.iter().find(|f| (f.area - 600.0).abs() < 1e-9).unwrap();
        let found = top.outline.unwrap();
        assert_eq!(found.beside, 4);
        let mean: f64 = (2.0 * 2000.0 / 3.0 + 2.0 * (3000.0 + 9000.0) + 18_000.0) / 100.0;
        assert!((found.length - 100.0).abs() < 1e-9 && (found.away - mean.sqrt()).abs() < 1e-9, "{found:?}");
        let along = found.along[0].max(found.along[1]);
        assert!((along - 360.0_f64.sqrt()).abs() < 1e-9 && found.along[0].min(found.along[1]) < 1e-9, "{found:?}");
    }

    /// The rim of a D of radius 5, whose arc of 300 degrees is drawn in two, is one arc: from either
    /// piece its middle is opposite the flat, and its ends are 2 x 5 sin(75 degrees) from that.
    #[test]
    fn the_arcs_of_a_parted_circle_are_one_run() {
        use solidcraft_math::det::DetMath;
        use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
        let at = |degrees: f64| Vec2::new(5.0 * degrees.to_radians().det_cos(), 5.0 * degrees.to_radians().det_sin());
        let arc = |from: f64, to: f64| Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: from.to_radians(), sweep: (to - from).to_radians() };
        let outer = Loop2 { segs: vec![arc(-150.0, -40.0), arc(-40.0, 150.0), Seg2::Line { a: at(150.0), b: at(-150.0) }] };
        let body = kernel::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0.0, 4.0).unwrap().remove(0);
        let picks = [-100.0, 60.0].map(|d| Vec3::new(at(d).x, at(d).y, 4.0));
        assert_eq!(edges_rounded(&body, &picks), 1);
        let shapes = rounded_shapes(&body, &picks, 1.0).unwrap().unwrap();
        let away = 10.0 * 75.0_f64.to_radians().det_sin();
        for (middle, shape) in &shapes {
            assert!(middle.dist(Vec3::new(5.0, 0.0, 4.0)) < 1e-9, "{middle:?}");
            assert!(shape.ends.iter().all(|e| (e - away).abs() < 1e-9), "{:?}", shape.ends);
        }
        assert!(shapes[0].1.same(&shapes[1].1));
    }

    /// How far a round reaches: its radius on a right or a blunt edge, further on a sharp one.
    #[test]
    fn a_round_reaches_further_on_a_sharp_edge() {
        assert!(reach(9.0, 0.0).is_some_and(|r| r > 9.0 && r < 9.2));
        assert!(reach(9.0, 0.7).is_some_and(|r| r > 9.0 && r < 9.2));
        assert!(reach(9.0, -0.5).is_some_and(|r| r >= 9.0 * (1.5_f64 / 0.5).sqrt()));
        assert_eq!(reach(9.0, -0.7), None);
    }
}
