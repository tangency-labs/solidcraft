//! What the sheet of a wall that steps in thickness does at each step ([`StepMode`], #32886).
//!
//! A wall that steps is several flat pairs with one face in common, its flat side: their other
//! faces stand at different distances from it, each reached from the next over faces that hold no
//! wall being built. A face that borders the flat side closes the wall, and leads from one level to
//! the next only where it falls from an edge of the higher one to an edge the lower one starts at
//! ([`Way`]): where the thin part is the narrower, one face is the step beside it and the thick
//! part's end past it. That is a [`Step`], read from the body's faces and edges, not from distances
//! or areas. Walls that step on both their sides have no flat side, and are said
//! ([`on_both_sides`]). The pairs are settled before any sheet is made ([`settle`]): on one level,
//! the pairs of a wall become one; connected, each keeps its own level and covers its own part once.
//! The build then joins them to the other walls as it joins any pair, and the faces between the
//! levels are made last, on the sheets as the joints left them ([`connect`]).

use std::collections::{BTreeMap, VecDeque};

use cad_geom::level_change::{
    abreast, along_one_edge, as_one, cut_at, edge_after, face_between, gap_between, height_over, level_with, loop_in, moved, on_curve, on_line,
    on_one_level, outlines_apart, rises_from, same_curve, side_by_side, spanned_by, stands_square, stretch_between, together, within_height,
};
use solidcraft_kernel::extrude_sheet;

use super::*;

/// What the sheet does where a wall steps in thickness.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum StepMode {
    /// Each thickness is a wall of its own, its sheet halfway through it: the sheets either side
    /// of a step stand apart, and two that cover the same part need a decision.
    #[default]
    Apart,
    /// One sheet through the whole wall, on one level: this far (mm) from its flat side, or
    /// halfway through its main wall (the thickness whose sheets cover the most, what pads stand
    /// on counted in; the thinner of two that cover as much).
    Level(Option<f64>),
    /// Each thickness on its own level, and a face between the two sheets' edges at each step.
    Connected,
}

/// Which pairs are thicknesses of one wall that steps: those between which no choice is left once
/// the caller has said what a step does. Empty until then ([`StepMode::Apart`]).
#[derive(Default)]
pub(super) struct OneWall(BTreeMap<(usize, usize), usize>);

impl OneWall {
    /// Read from the body's faces, as [`steps_of`] reads the steps of the pairs built. Every pair
    /// found is asked about here, so what stops the way is each face of a pair parallel to the
    /// wall, and what closes a wall that is sure to be one.
    ///
    /// # Errors
    /// A refusal of the kernel's; work that was stopped.
    pub(super) fn of(body: &Body, q: &Query, pairs: &[Pair], how: StepMode) -> Result<OneWall> {
        let on = by_face(pairs);
        if how == StepMode::Apart || on.values().all(|list| list.len() < 2) {
            return Ok(OneWall::default());
        }
        let borders = borders_of(body, q);
        let matching = edge_slack(body);
        let rims = rims_of(q, &borders, pairs.iter().filter(|p| p.confidence == Confidence::High), matching);
        let ways = ways_down(q, pairs, matching)?;
        // Pairs with a face in common are parallel, and so are those they lead to.
        let mut parallel = Groups((0..pairs.len()).collect());
        for list in on.values() {
            for (i, j) in list.iter().zip(list.iter().skip(1)) {
                parallel.join(*i, *j);
            }
        }
        let mut held: BTreeMap<usize, HashSet<usize>> = BTreeMap::new();
        for (i, p) in pairs.iter().enumerate().filter(|(_, p)| can_step(p)) {
            held.entry(parallel.of(i)).or_default().extend(p.faces);
        }
        let mut walls = BTreeMap::new();
        for (flat, list) in on.iter().filter(|(_, list)| list.len() > 1) {
            let others: Vec<(usize, usize)> = list.iter().filter_map(|i| pairs.get(*i).map(|p| (*i, across(p, *flat)))).collect();
            let Some(held) = list.first().and_then(|i| held.get(&parallel.of(*i))) else { continue };
            let mut wall = Groups((0..others.len()).collect());
            for (a, (_, from)) in others.iter().enumerate() {
                let (_, mut reached) = over_steps(&borders, *from, *flat, held, &rims);
                reached.extend(ways.iter().filter(|w| (w.flat, w.from) == (*flat, *from) && w.open(&borders, held, &rims)).map(|w| w.to));
                for (b, _) in others.iter().enumerate().filter(|(_, (_, to))| reached.contains(to)) {
                    wall.join(a, b);
                }
            }
            walls.extend(others.iter().enumerate().map(|(k, (i, _))| ((*flat, *i), wall.of(k))));
        }
        Ok(OneWall(walls))
    }

    /// Whether pairs `i` and `j`, of the faces `p` and `r`, are two thicknesses of one wall.
    pub(super) fn holds(&self, (i, p): (usize, [usize; 2]), (j, r): (usize, [usize; 2])) -> bool {
        p.iter().filter(|f| r.contains(f)).any(|f| self.0.get(&(*f, i)).is_some_and(|wall| self.0.get(&(*f, j)) == Some(wall)))
    }
}

/// What a pair, and the sheet made of it, takes in of the steps of its wall.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Stepped {
    /// The faces that carry the pair's first and second face on at other distances.
    pub(super) also: [Vec<usize>; 2],
    /// The pairs its sheet runs through on its own level, by their faces.
    pub(super) through: Vec<[usize; 2]>,
    /// The faces between its level and the others' that the sheets stand for: not those of a step
    /// left open.
    pub(super) between: Vec<usize>,
    /// The faces its wall steps over to a level that has a sheet of its own: the sheet ends where
    /// the step does, not where such a face would close the wall.
    pub(super) over: Vec<usize>,
    /// What of it another thickness covers, cut out of it: never a hole to fill.
    cut: Vec<Region2>,
    /// What the sheet says of its level, for the report.
    pub(super) note: Option<String>,
}

impl Stepped {
    /// Whether hole `h` of the sheet of `faces` is where another thickness's sheet lies.
    pub(super) fn cuts(&self, h: &Loop2, faces: [usize; 2]) -> Result<bool> {
        if self.cut.is_empty() {
            return Ok(false);
        }
        let hole = [Region2 { outer: h.ccw(), holes: Vec::new() }];
        Ok(!boolean(&hole, &self.cut, BoolOp::Intersect, faces)?.is_empty())
    }

    /// The sides of a sheet's outline `corners` that solid edge `edge`, seen on its plane, lies
    /// along a part of. Only a sheet that runs on through other thicknesses has them: one side of
    /// it goes on past the end of an edge, where the wall steps and the next edge begins.
    pub(super) fn sides_over(&self, corners: &[[f64; 3]], edge: [[f64; 3]; 2], matching: f64) -> Vec<usize> {
        if self.through.is_empty() {
            return Vec::new();
        }
        let next = corners.iter().cycle().skip(1);
        corners.iter().zip(next).enumerate().filter(|(_, (a, b))| spanned_by(edge, &[[**a, **b]], matching)).map(|(k, _)| k).collect()
    }
}

/// How the notes of a sheet on one level start: [`report_chosen`] tells the user.
pub(super) const ONE_LEVEL: &str = "it runs on at one level";

/// How the note of a sheet whose wall has no step to place a level at starts: told as well.
pub(super) const NO_STEP: &str = "`level` places nothing";

/// The slack of the region booleans here (mm), as the joints' own ([`split_at_steps`]).
const SLACK: f64 = 1e-7;

/// Why the two sheets at a step are not connected.
const CURVED: &str = "part of the step follows a curve, and only a square step round a whole pad or recess is connected along one yet";
const UNMATCHED: &str = "part of the step has no edge across from it";
const FOOT: &str = "something else stands against the step, and what of the wall the pad alone covers could not be told";
const LEDGE: &str = "another thickness between the two is not built";
const OVERLAP: &str = "the two sheets cover some of the same wall";
const SHORT: &str = "the joints with other walls left no edge along the step";
const BOTH: &str = "the wall steps on both its sides there, and only a step with a flat side across from it is connected or run through yet";
const OPEN_END: &str = "it ends inside the wall, and an edge there meets no other sheet";

/// How far two faces turn from one another at an edge that is a corner (radians).
const CORNER: f64 = 1e-3;

/// Two flat pairs one wall steps between.
struct Step {
    /// The face they share: the flat side, or the piece of it on one side of another wall.
    flat: usize,
    /// The pairs, the lower index first, and each one's face that is not the flat side.
    pairs: [usize; 2],
    others: [usize; 2],
    /// The faces the step is made of.
    between: Vec<usize>,
    /// Its straight runs.
    straight: Vec<Run>,
    /// The edges of each pair's own face along the step.
    edges: [Vec<usize>; 2],
    /// Whether every edge of the two faces along the step is square across from one of the other's.
    square: bool,
    /// Why an edge along the step has no straight run across from it, when one has none.
    loose: Option<&'static str>,
    /// Whether one of its faces is a level of its own, parallel to the wall.
    ledge: bool,
}

/// A straight run of a step: an edge of each of the two levels, one across from the other, as far
/// as the step lies between them.
#[derive(Clone, Copy)]
struct Run {
    on: [[[f64; 3]; 2]; 2],
    /// Whether what lies between runs from an end of one edge to an end of the other, at each end:
    /// the corner of a pad with leaning sides. Else it ends square to them, with both.
    own: [bool; 2],
    /// Whether the wall ends there, at each end: beside the end of the lower level, what lies
    /// between goes on down to the flat side.
    closed: [bool; 2],
}

impl Run {
    /// This run and `other` as one, when they lie on the same two lines.
    fn with(&self, other: &Run, slack: f64) -> Option<Run> {
        let on = [as_one(self.on[0], other.on[0], slack)?, as_one(self.on[1], other.on[1], slack)?];
        // Each end is one of theirs, and is as it was there.
        let at_end = |k: usize, said: fn(&Run) -> [bool; 2]| {
            [self, other].into_iter().any(|r| r.on[0].iter().zip(said(r)).any(|(p, yes)| yes && together(*p, on[0][k], slack)))
        };
        Some(Run { on, own: [0, 1].map(|k| at_end(k, |r| r.own)), closed: [0, 1].map(|k| at_end(k, |r| r.closed)) })
    }
}

/// A way down a step from a face of a wall to a lower one, each across from the same flat side.
struct Way {
    flat: usize,
    from: usize,
    /// The edge of `from` it starts at, where the first face over falls toward the flat side.
    edge: usize,
    to: usize,
    /// The edge of `to` it ends at, where the last face over rises away from the flat side: past it
    /// the wall goes on, lower.
    onto: usize,
    /// The faces it runs over, each beside the edge it starts at.
    over: Vec<usize>,
}

impl Way {
    /// Whether nothing on it is one of the faces `held` or closes another wall (`rims`). A face
    /// that closes a wall by bordering its flat side is a step all the same, where the way runs.
    fn open(&self, borders: &[Vec<usize>], held: &HashSet<usize>, rims: &HashSet<usize>) -> bool {
        let closes = |f: usize| rims.contains(&f) && !borders.get(f).is_some_and(|b| b.contains(&self.flat));
        !rims.contains(&self.from) && !rims.contains(&self.to) && !self.over.iter().any(|f| held.contains(f) || closes(*f))
    }
}

/// How the sheets of two pairs are connected at a step.
pub(super) struct Link {
    pub(super) pairs: [usize; 2],
    faces: [usize; 2],
    by: Between,
    /// The flat side they share, and its plane; none where they share none.
    flat: Option<(usize, OutwardPlane)>,
    /// The faces the step is made of.
    between: Vec<usize>,
    /// Why some of the step is not connected.
    why: Option<&'static str>,
}

impl Link {
    /// Whether the two walls are thicknesses of one with a flat side.
    pub(super) fn steps(&self) -> bool {
        self.flat.is_some()
    }
}

enum Between {
    /// A flat face between each two edges.
    Straight(Vec<Run>),
    /// The outline of the opening the step runs round, on the first level's plane, carried the
    /// height to the second's.
    Round(Plane, Loop2, f64),
    /// Nothing: the two sheets lie on one level.
    Level,
}

/// The pairs a build makes its sheets of, and the links between them.
pub(super) struct Settled {
    pub(super) pairs: Vec<Pair>,
    pub(super) links: Vec<Link>,
}

/// Whether a pair can step: its faces are two parallel planes.
fn can_step(p: &Pair) -> bool {
    p.round.is_none() && p.draft == 0.0
}

/// The faces each face borders.
fn borders_of(body: &Body, q: &Query) -> Vec<Vec<usize>> {
    let mut borders: Vec<Vec<usize>> = vec![Vec::new(); body.face_count()];
    for e in 0..body.edge_count() {
        if let [fa, fb] = q.edge_faces(e).as_slice() {
            for (f, g) in [(*fa, *fb), (*fb, *fa)] {
                if let Some(list) = borders.get_mut(f).filter(|l| f != g && !l.contains(&g)) {
                    list.push(g);
                }
            }
        }
    }
    borders
}

/// The faces that close one of `walls`: bordering both its faces and nowhere outside them, as a
/// rib's free end and its top do, and the side of a pad that the rib stands against does not. Such
/// a face is never a level of the wall the rib stands on, nor a way over a step.
fn rims_of<'a>(q: &Query, borders: &[Vec<usize>], walls: impl Iterator<Item = &'a Pair>, matching: f64) -> HashSet<usize> {
    let mut rims = HashSet::new();
    for p in walls {
        let [a, b] = p.faces;
        let (Some(on_a), Some(on_b)) = (borders.get(a), borders.get(b)) else { continue };
        let half = 0.5 * p.thickest + level_slack(matching);
        let between =
            |f: usize| p.round.is_some() || edge_points(q, f).is_some_and(|points| within_height(&points, p.mid.point, p.mid.outward, half));
        rims.extend(on_a.iter().copied().filter(|f| on_b.contains(f) && between(*f)));
    }
    rims
}

/// From face `from` over the faces that are neither in `held` nor in `rims` nor border `flat`:
/// those faces, and the held ones they (or `from`) border.
fn over_steps(borders: &[Vec<usize>], from: usize, flat: usize, held: &HashSet<usize>, rims: &HashSet<usize>) -> (HashSet<usize>, HashSet<usize>) {
    let next = |f: usize| borders.get(f).map_or(&[][..], Vec::as_slice);
    let (mut between, mut reached) = (HashSet::new(), HashSet::new());
    let mut open = vec![from];
    while let Some(f) = open.pop() {
        for g in next(f).iter().copied().filter(|g| *g != flat && *g != from && !rims.contains(g)) {
            if held.contains(&g) {
                reached.insert(g);
            } else if !next(g).contains(&flat) && between.insert(g) {
                open.push(g);
            }
        }
    }
    (between, reached)
}

/// Whether face `side`, over edge `e` from a face square to `up`, rises along `up` from there
/// (else it falls). `None` when it does both, or cannot be read.
fn rises(q: &Query, e: usize, side: usize, up: [f64; 3], matching: f64) -> Option<bool> {
    if let Some(outward) = q.sharp_edge_side(e, CORNER, matching) {
        return Some(!outward);
    }
    // One face runs into the other, as a fillet does.
    let [t0, t1] = q.edge_interval(e)?;
    let at = array(q.edge_at(e, 0.5 * (t0 + t1))?.0);
    rises_from(&edge_points(q, side)?, at, up, level_slack(matching))
}

/// Edge `e` seen on the plane `on`: its ends where it is straight, else points along it.
enum Course {
    Line([[f64; 3]; 2]),
    Curve(Vec<[f64; 3]>),
}

fn course(q: &Query, e: usize, on: &OutwardPlane) -> Result<Option<Course>> {
    if q.edge_is_line(e) {
        return Ok(straight(q, e, on)?.map(Course::Line));
    }
    Ok(seen(q, e, on, 16)?.map(Course::Curve))
}

impl Course {
    /// Whether the two run beside one another over some of their length.
    fn beside(&self, other: &Course, slack: f64) -> bool {
        match (self, other) {
            (Course::Line(a), Course::Line(b)) => side_by_side(*a, *b, slack),
            (Course::Curve(a), Course::Curve(b)) => abreast(a, b, slack),
            _ => false,
        }
    }
}

/// From edge `e` over face `first` and on over the faces `may` takes, across edges that run beside
/// `e` seen on the plane `on`, to the faces `ends` takes: the edge each is reached at, and the faces
/// run over on the way there.
fn over_from(
    q: &Query,
    on: &OutwardPlane,
    (e, first): (usize, usize),
    may: &dyn Fn(usize) -> bool,
    ends: &dyn Fn(usize) -> bool,
    slack: f64,
) -> Result<Vec<(usize, Vec<usize>)>> {
    let Some(here) = course(q, e, on)? else { return Ok(Vec::new()) };
    let mut came: BTreeMap<usize, Option<usize>> = BTreeMap::from([(first, None)]);
    let mut open = VecDeque::from([first]);
    let mut out = Vec::new();
    while let Some(f) = open.pop_front() {
        for x in face_edges(q, f).into_iter().filter(|x| *x != e) {
            let Some(g) = over_edge(q, x, f) else { continue };
            let there = ends(g);
            if !there && (came.contains_key(&g) || !may(g)) {
                continue;
            }
            if !course(q, x, on)?.is_some_and(|c| here.beside(&c, slack)) {
                continue;
            }
            if there {
                let mut over = vec![f];
                while let Some(Some(back)) = over.last().and_then(|f| came.get(f)).copied() {
                    over.push(back);
                }
                over.reverse();
                out.push((x, over));
            } else {
                came.insert(g, Some(f));
                open.push_back(g);
            }
        }
    }
    Ok(out)
}

/// Whether face `f` lies on one level of the wall whose mid-plane is `mid`.
fn is_level(q: &Query, f: usize, mid: &OutwardPlane, slack: f64) -> bool {
    edge_points(q, f).is_some_and(|points| on_one_level(&points, mid.point, mid.outward, slack))
}

/// The ways down a step from face `from` of pair `p`, whose flat side (`flat`) is its other face, to
/// the faces `ends` takes: over faces that hold no level of the wall.
fn ways_from(q: &Query, p: &Pair, [flat, from]: [usize; 2], ends: &dyn Fn(usize) -> bool, matching: f64) -> Result<Vec<Way>> {
    let slack = level_slack(matching);
    // A pair's mid-plane faces the way its first face does.
    let up = if p.faces[0] == from { p.mid.outward } else { p.mid.outward.map(|x| -x) };
    let may = |g: usize| g != flat && g != from && !ends(g) && !is_level(q, g, &p.mid, slack);
    let mut out = Vec::new();
    for edge in face_edges(q, from) {
        let Some(first) = over_edge(q, edge, from).filter(|g| may(*g)) else { continue };
        if rises(q, edge, first, up, matching) != Some(false) {
            continue;
        }
        for (onto, over) in over_from(q, &p.mid, (edge, first), &may, ends, slack)? {
            let Some((last, to)) = over.last().and_then(|f| Some((*f, over_edge(q, onto, *f)?))) else { continue };
            if rises(q, onto, last, up, matching) == Some(true) {
                out.push(Way { flat, from, edge, to, onto, over });
            }
        }
    }
    Ok(out)
}

/// The ways down a step between any two of `pairs` with a face in common.
fn ways_down(q: &Query, pairs: &[Pair], matching: f64) -> Result<Vec<Way>> {
    let mut out = Vec::new();
    for (flat, list) in by_face(pairs).into_iter().filter(|(_, list)| list.len() > 1) {
        let walls: Vec<(&Pair, usize)> = list.iter().filter_map(|i| pairs.get(*i).map(|p| (p, across(p, flat)))).collect();
        let levels: HashSet<usize> = walls.iter().map(|(_, f)| *f).collect();
        for (p, from) in &walls {
            out.extend(ways_from(q, p, [flat, *from], &|g| g != *from && levels.contains(&g), matching)?);
        }
    }
    Ok(out)
}

/// Which two of `pairs` are one wall that steps on both its sides: they have no face in common, and
/// of each the face on either side leads down a step to the other's, or up one. Each two by their
/// indices, with whether their mid-planes lie on one level.
fn on_both_sides(q: &Query, pairs: &[Pair], matching: f64) -> Result<Vec<([usize; 2], bool)>> {
    let slack = level_slack(matching);
    let held: HashSet<usize> = pairs.iter().flat_map(|p| p.faces).collect();
    let leads = |p: &Pair, [flat, from]: [usize; 2], to: usize| -> Result<bool> {
        Ok(ways_from(q, p, [flat, from], &|g| g == to, matching)?.iter().any(|w| !w.over.iter().any(|f| held.contains(f))))
    };
    let mut out = Vec::new();
    for (i, p) in pairs.iter().enumerate().filter(|(_, p)| can_step(p)) {
        for (j, r) in pairs.iter().enumerate().skip(i + 1).filter(|(_, r)| can_step(r)) {
            if !same_direction(p.mid.outward, r.mid.outward) || p.faces.iter().any(|f| r.faces.contains(f)) {
                continue;
            }
            // The material of one goes on into the other's: how far apart they are along the wall.
            let off = distance_along(r.mid.point, p.mid.point, p.mid.outward).abs();
            if off >= 0.5 * (p.thickness + r.thickness) - slack {
                continue;
            }
            let ([a, b], [mut c, mut d]) = (p.faces, r.faces);
            // The faces on the same side of each.
            if distance_along(moved(r.mid.point, r.mid.outward, 1.0), r.mid.point, p.mid.outward) < 0.0 {
                (c, d) = (d, c);
            }
            let on_a = leads(p, [b, a], c)? || leads(r, [d, c], a)?;
            if on_a && (leads(p, [a, b], d)? || leads(r, [c, d], b)?) {
                out.push(([i, j], off <= slack));
            }
        }
    }
    Ok(out)
}

/// Pair `p`'s face that is not `flat`.
fn across(p: &Pair, flat: usize) -> usize {
    let [a, b] = p.faces;
    if a == flat { b } else { a }
}

/// The pairs (indices) in each face, of the pairs that can step.
fn by_face(pairs: &[Pair]) -> BTreeMap<usize, Vec<usize>> {
    let mut on: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, p) in pairs.iter().enumerate().filter(|(_, p)| can_step(p)) {
        for f in p.faces {
            on.entry(f).or_default().push(i);
        }
    }
    on
}

/// Edge `e` seen on the plane `on`, at `count + 1` points spread evenly along it. `None` when it
/// cannot be read.
fn seen(q: &Query, e: usize, on: &OutwardPlane, count: u32) -> Result<Option<Vec<[f64; 3]>>> {
    let Some([t0, t1]) = q.edge_interval(e) else { return Ok(None) };
    let mut out = Vec::new();
    for k in 0..=count {
        let Some((p, _)) = q.edge_at(e, t0 + (t1 - t0) * (f64::from(k) / f64::from(count))) else { return Ok(None) };
        out.push(ms::onto_plane(on, array(p)).map_err(ops_err("an edge at a step"))?);
    }
    Ok(Some(out))
}

/// The ends of `e` seen on `on`, where it is a straight edge.
fn straight(q: &Query, e: usize, on: &OutwardPlane) -> Result<Option<[[f64; 3]; 2]>> {
    if !q.edge_is_line(e) {
        return Ok(None);
    }
    Ok(seen(q, e, on, 1)?.and_then(|ends| ends.try_into().ok()))
}

/// The outlines of pair `p`'s sheet, its holes and the openings it is filled over, each as its
/// corners on the pair's mid-plane.
fn loops_on_level(p: &Pair, matching: f64) -> Result<Vec<Vec<[f64; 3]>>> {
    let frame = frame_of(&p.frame);
    let loops = p.shared.iter().flat_map(Region2::loops).chain(p.filled.iter().map(|r| &r.outer));
    loops
        .map(|lp| -> Result<Vec<[f64; 3]>> {
            let region = Region2 { outer: lp.clone(), holes: Vec::new() };
            let corners = outline_in_space(&frame, &region, matching)?;
            corners.into_iter().map(|at| ms::onto_plane(&p.mid, at).map_err(ops_err("an outline at a step"))).collect()
        })
        .collect()
}

/// The part of straight `edge` that a side of one of `loops` lies along; `None` when none does.
fn part_on(edge: [[f64; 3]; 2], loops: &[Vec<[f64; 3]>], matching: f64) -> Option<[[f64; 3]; 2]> {
    // An edge on no side comes back as it is, whatever became of the sides.
    let on = loops.iter().find(|corners| edge_after(edge, corners, &[], matching).is_none())?;
    edge_after(edge, on, on, matching)
}

/// The face across edge `e` from `f`.
fn over_edge(q: &Query, e: usize, f: usize) -> Option<usize> {
    q.edge_faces(e).into_iter().find(|g| *g != f)
}

/// The steps between `pairs`: every two that share a face and stand on different levels, joined
/// over faces that hold none of the pairs and do not border the shared one, or by a [`Way`] down.
fn steps_of(body: &Body, q: &Query, pairs: &[Pair], matching: f64) -> Result<Vec<Step>> {
    let on = by_face(pairs);
    let shared: Vec<(usize, &Vec<usize>)> = on.iter().filter(|(_, l)| l.len() > 1).map(|(f, l)| (*f, l)).collect();
    if shared.is_empty() {
        return Ok(Vec::new());
    }
    let borders = borders_of(body, q);
    let held: HashSet<usize> = pairs.iter().flat_map(|p| p.faces).collect();
    let rims = rims_of(q, &borders, pairs.iter(), matching);
    let mut ways = ways_down(q, pairs, matching)?;
    ways.retain(|w| w.open(&borders, &held, &rims));
    let mut out = Vec::new();
    for (flat, list) in shared {
        let walls: Vec<(usize, &Pair, usize)> = list.iter().filter_map(|i| pairs.get(*i).map(|p| (*i, p, across(p, flat)))).collect();
        let reach: Vec<_> = walls.iter().map(|(_, _, other)| over_steps(&borders, *other, flat, &held, &rims)).collect();
        for (a, ((i, p, pf), (from_p, to))) in walls.iter().zip(&reach).enumerate() {
            for ((j, r, rf), (from_r, _)) in walls.iter().zip(&reach).skip(a + 1) {
                let down: Vec<&Way> =
                    ways.iter().filter(|w| w.flat == flat && ([w.from, w.to] == [*pf, *rf] || [w.from, w.to] == [*rf, *pf])).collect();
                if (!to.contains(rf) && down.is_empty()) || (p.thickness - r.thickness).abs() <= level_slack(matching) {
                    continue;
                }
                let mut between: Vec<usize> = if to.contains(rf) { from_p.intersection(from_r).copied().collect() } else { Vec::new() };
                between.sort_unstable();
                out.extend(step_between(q, flat, &walls, [(*i, *p, *pf), (*j, *r, *rf)], (between, &down), matching)?);
            }
        }
    }
    Ok(out)
}

/// The step between two pairs (each with its index and its own face) over the faces `open`, which
/// don't border the flat side, and the ways `down`. `walls` are all the pairs with that flat side.
/// `None` when every edge of the two along those faces is at a step to another of them: the two
/// are reached from one another round a corner, and lie nowhere side by side.
fn step_between(
    q: &Query,
    flat: usize,
    walls: &[(usize, &Pair, usize)],
    [(i, p, pf), (j, r, rf)]: [(usize, &Pair, usize); 2],
    (open, down): (Vec<usize>, &[&Way]),
    matching: f64,
) -> Result<Option<Step>> {
    let slack = level_slack(matching);
    // The edges of a pair's own face along the step, where the pair's sheet has them: another wall
    // standing on the flat side splits it, and each pair then has only its part of the step. A face
    // that borders the flat side is the step only along the ways over it.
    let along = |p: &Pair, f: usize| -> Result<Vec<usize>> {
        let loops = loops_on_level(p, matching)?;
        let on_way = |e: usize| down.iter().any(|w| (w.from, w.edge) == (f, e) || (w.to, w.onto) == (f, e));
        let mut out = Vec::new();
        for e in face_edges(q, f).into_iter().filter(|e| over_edge(q, *e, f).is_some_and(|g| open.contains(&g)) || on_way(*e)) {
            if straight(q, e, &p.mid)?.is_none_or(|edge| part_on(edge, &loops, matching).is_some()) {
                out.push(e);
            }
        }
        Ok(out)
    };
    let (ours, theirs) = (along(p, pf)?, along(r, rf)?);
    // A face between them that lies on one level is another thickness of the wall.
    let ledges: Vec<usize> = open.iter().copied().filter(|f| is_level(q, *f, &p.mid, slack)).collect();
    // Each edge of ours with those of theirs it runs beside, over the straight edges between: never
    // over another thickness, which is no slope from one to the other.
    let mut runs: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut add = |e: usize, other: usize, over: Vec<usize>| {
        let both = q.edge_is_line(e) && q.edge_is_line(other) && ours.contains(&e) && theirs.contains(&other);
        if both && !runs.iter().any(|(x, y, _)| (*x, *y) == (e, other)) {
            runs.push((e, other, over));
        }
    };
    for e in &ours {
        let Some(first) = over_edge(q, *e, pf).filter(|g| open.contains(g)) else { continue };
        for (other, over) in over_from(q, &p.mid, (*e, first), &|g| open.contains(&g) && !ledges.contains(&g), &|g| g == rf, slack)? {
            add(*e, other, over);
        }
    }
    for w in down {
        if w.from == pf {
            add(w.edge, w.onto, w.over.clone());
        } else {
            add(w.onto, w.edge, w.over.iter().rev().copied().collect());
        }
    }
    // Square: each edge of either across one face from an edge that lies on it, seen on the wall.
    let faces_it = |e: usize, f: usize, to: usize| -> Result<bool> {
        let (Some(side), Some(here)) = (over_edge(q, e, f), seen(q, e, &p.mid, 4)?) else { return Ok(false) };
        // Another wall standing against the step can cut its edges into pieces, not alike above and
        // below: the face between them is square all the same when all of it lies over the edge.
        if let (Some(line), Some(points)) = (straight(q, e, &p.mid)?, edge_points(q, side)) {
            let mut over = true;
            for at in points {
                over = over && on_line(line, ms::onto_plane(&p.mid, at).map_err(ops_err("a face at a step"))?, level_slack(matching));
            }
            return Ok(over);
        }
        let mut across = false;
        for other in face_edges(q, side).into_iter().filter(|x| over_edge(q, *x, side) == Some(to)) {
            if seen(q, other, &p.mid, 4)?.is_some_and(|there| same_curve(&here, &there, level_slack(matching))) {
                return Ok(true);
            }
            across = true;
        }
        // One of the two runs on past the other: the face is square when it stands square to the
        // wall wherever it is read.
        let height = (p.thickness - r.thickness).abs();
        Ok(across && normals_at_edges(q, side, matching).is_some_and(|n| stands_square(&n, p.mid.outward, height, level_slack(matching))))
    };
    // Where three or more thicknesses meet, the faces between two of them lead on to those between
    // the others: an edge that runs beside another thickness's is at the step to that one, as are
    // the faces from one to the other.
    let mut elsewhere: Vec<usize> = Vec::new();
    let mut over_there: HashSet<usize> = HashSet::new();
    for (edges, own, f, to) in [(&ours, p, pf, rf), (&theirs, r, rf, pf)] {
        let other_step = |g: usize| walls.iter().any(|(_, w, x)| *x == g && g != f && g != to && (w.thickness - own.thickness).abs() > slack);
        for e in edges.iter().filter(|e| !runs.iter().any(|(x, y, _)| x == *e || y == *e)) {
            let Some(first) = over_edge(q, *e, f).filter(|g| open.contains(g)) else { continue };
            let led = over_from(q, &p.mid, (*e, first), &|g| open.contains(&g) && !ledges.contains(&g), &other_step, slack)?;
            if !led.is_empty() {
                elsewhere.push(*e);
                over_there.extend(led.into_iter().flat_map(|(_, over)| over));
            }
        }
    }
    let here = |edges: &[usize]| -> Vec<usize> { edges.iter().copied().filter(|e| !elsewhere.contains(e)).collect() };
    let (our_own, their_own) = (here(&ours), here(&theirs));
    if !elsewhere.is_empty() && our_own.is_empty() && their_own.is_empty() {
        return Ok(None);
    }
    let mut square = !our_own.is_empty() && !their_own.is_empty();
    for (edges, f, to) in [(&our_own, pf, rf), (&their_own, rf, pf)] {
        for e in edges {
            square = square && faces_it(*e, f, to)?;
        }
    }
    let mut lines: Vec<Run> = Vec::new();
    let mut lost = false;
    let (our_loops, their_loops) = (loops_on_level(p, matching)?, loops_on_level(r, matching)?);
    let flat_side = flat_plane(p, flat);
    for (e, other, over) in &runs {
        let (Some(a), Some(b)) = (straight(q, *e, &p.mid)?, straight(q, *other, &r.mid)?) else { continue };
        let (Some(a), Some(b)) = (part_on(a, &our_loops, matching), part_on(b, &their_loops, matching)) else { continue };
        // Either edge may run on past the other: the step lies between them only as far as both go,
        // or from an end of one to an end of the other where its own corner runs so.
        let own = own_ends(q, over, [(*e, a, &p.mid), (*other, b, &r.mid)], slack)?;
        let Some(on) = stretch_between(a, b, own, slack) else {
            lost = true;
            continue;
        };
        let (low, side, mid, ends) = if r.thickness < p.thickness { (*other, over.last(), &r.mid, on[1]) } else { (*e, over.first(), &p.mid, on[0]) };
        let mut closed = [false; 2];
        for (end, closed) in ends.into_iter().zip(&mut closed) {
            *closed = side.is_some_and(|f| goes_down(q, (low, *f), (end, mid), &flat_side, slack));
        }
        lines.push(Run { on, own, closed });
    }
    let loose: Vec<usize> = our_own
        .iter()
        .filter(|e| !runs.iter().any(|(x, ..)| x == *e))
        .chain(their_own.iter().filter(|e| !runs.iter().any(|(_, x, _)| x == *e)))
        .copied()
        .collect();
    let loose = (lost || !loose.is_empty()).then(|| if loose.iter().all(|e| q.edge_is_line(*e)) { UNMATCHED } else { CURVED });
    let lines = if square { made_one(lines, [&our_loops, &their_loops], matching) } else { lines };
    let mut between = open;
    between.retain(|f| !over_there.contains(f) || runs.iter().any(|(.., over)| over.contains(f)));
    between.extend(down.iter().flat_map(|w| w.over.iter().copied()));
    between.sort_unstable();
    between.dedup();
    let ledge = !ledges.is_empty();
    Ok(Some(Step { flat, pairs: [i, j], others: [pf, rf], between, straight: lines, edges: [ours, theirs], square, loose, ledge }))
}

/// Face `f`'s normals at the points of its edges. `None` when one of them cannot be read.
fn normals_at_edges(q: &Query, f: usize, matching: f64) -> Option<Vec<[f64; 3]>> {
    let normal = |at: [f64; 3]| q.face_uv(f, vec3(at), matching).and_then(|uv| q.face_normal(f, uv)).map(array);
    edge_points(q, f)?.into_iter().map(normal).collect()
}

/// The two ends of edge `e`.
fn ends_of(q: &Query, e: usize) -> Option<[[f64; 3]; 2]> {
    let [t0, t1] = q.edge_interval(e)?;
    Some([array(q.edge_at(e, t0)?.0), array(q.edge_at(e, t1)?.0)])
}

/// Pair `p`'s face `flat` as a plane, facing as the pair's mid-plane does.
fn flat_plane(p: &Pair, flat: usize) -> OutwardPlane {
    let [first, second] = p.points;
    OutwardPlane { point: if p.faces[0] == flat { first } else { second }, outward: p.mid.outward }
}

/// Whether face `f`, which edge `low` of a level ends on, goes on down to the flat side beside the
/// end of `low` that is seen on the level's mid-plane at the point given: an edge of `f` leads from
/// one to the other. The wall ends there. Where it leads up, or nowhere, more of the wall lies beside.
fn goes_down(q: &Query, (low, f): (usize, usize), (at, mid): ([f64; 3], &OutwardPlane), flat: &OutwardPlane, slack: f64) -> bool {
    let is_end = |p: &[f64; 3]| ms::onto_plane(mid, *p).is_ok_and(|seen| together(seen, at, slack));
    let Some(corner) = ends_of(q, low).and_then(|ends| ends.into_iter().find(is_end)) else { return false };
    let on_flat = |p: [f64; 3]| distance_along(p, flat.point, flat.outward).abs() <= slack;
    face_edges(q, f)
        .into_iter()
        .filter(|e| *e != low)
        .filter_map(|e| ends_of(q, e))
        .any(|[s, t]| (together(s, corner, slack) && on_flat(t)) || (together(t, corner, slack) && on_flat(s)))
}

/// Whether the step over the faces `over`, in order, runs from an end of one of two edges to an end
/// of the other that isn't level with it, at each end of the first: each edge with the part of it
/// that is the step's, and the plane that part is seen on. It does where an edge of the body leads
/// at a slant over each face from one end to the other, as at the corner of a pad with leaning
/// sides. Ends that are level with one another say nothing: the step is as long as both edges.
fn own_ends(q: &Query, over: &[usize], [a, b]: [(usize, [[f64; 3]; 2], &OutwardPlane); 2], slack: f64) -> Result<[bool; 2]> {
    let (Some(from), Some(to)) = (ends_of(q, a.0), ends_of(q, b.0)) else { return Ok([false; 2]) };
    // The ends of the edge that are ends of its part: each with where it is seen.
    let kept = |[s, t]: [[f64; 3]; 2], part: [[f64; 3]; 2], on: &OutwardPlane| -> Result<Vec<([f64; 3], [f64; 3])>> {
        let mut out = Vec::new();
        for at in [s, t] {
            let seen = ms::onto_plane(on, at).map_err(ops_err("an edge at a step"))?;
            if part.iter().any(|p| together(*p, seen, slack)) {
                out.push((at, seen));
            }
        }
        Ok(out)
    };
    let to = kept(to, b.1, b.2)?;
    let mut own = [false; 2];
    for (at, seen) in kept(from, a.1, a.2)? {
        let mut reached = vec![at];
        for f in over {
            let edges: Vec<[[f64; 3]; 2]> = face_edges(q, *f).into_iter().filter_map(|e| ends_of(q, e)).collect();
            reached = along_one_edge(&reached, &edges, slack);
        }
        if to.iter().any(|(t, there)| !level_with(a.1, seen, *there, slack) && reached.iter().any(|p| together(*p, *t, slack))) {
            for (own, end) in own.iter_mut().zip(a.1) {
                *own = *own || together(end, seen, slack);
            }
        }
    }
    Ok(own)
}

/// How near two edges of `body` must lie to be matched, as the joints match them.
fn edge_slack(body: &Body) -> f64 {
    (body.size() * 1e-6).max(1e-6) * 100.0
}

/// How far apart two levels of a wall must lie to be two, and the two edges of a step that leans,
/// how wide a part of a wall must be to be one ([`only_touch`]), and how nearly a step is square or
/// its edges are parallel or on one line: the body's own tolerance. The joints' `matching` is for
/// telling which edge is which, and on a large part lies past a real difference: it never decides
/// what shape the sheet has.
fn level_slack(matching: f64) -> f64 {
    matching * 0.01
}

/// `lines`, the straight runs of a square step, with those either side of a wall that stands
/// against the step made one: both sheets carry on there (`loops`, their outlines), and so does the
/// face between them.
fn made_one(lines: Vec<Run>, loops: [&Vec<Vec<[f64; 3]>>; 2], matching: f64) -> Vec<Run> {
    let one_side = |line: [[f64; 3]; 2], loops: &Vec<Vec<[f64; 3]>>| {
        loops
            .iter()
            .any(|corners| corners.iter().zip(corners.iter().skip(1).chain(corners.first())).any(|(p, q)| spanned_by(line, &[[*p, *q]], matching)))
    };
    let mut out: Vec<Run> = Vec::new();
    for mut line in lines {
        // Each it joins may bring it up to one more.
        while let Some((k, whole)) = out.iter().enumerate().find_map(|(k, run)| {
            let whole = run.with(&line, level_slack(matching))?;
            (one_side(whole.on[0], loops[0]) && one_side(whole.on[1], loops[1])).then_some((k, whole))
        }) {
            out.remove(k);
            line = whole;
        }
        out.push(line);
    }
    out
}

/// What pair `p` shares, exactly, in the coordinates of `to`, the frame of a pair parallel to it.
fn regions_in(p: &Pair, to: &Plane) -> Result<Vec<Region2>> {
    if p.frame == *to {
        return Ok(p.shared.clone());
    }
    let (from, to) = (frame_of(&p.frame), frame_of(to));
    let place = |at: [f64; 2]| -> Result<Vec2> {
        let on = ms::from_frame(&from, at).map_err(ops_err("a wall's outline at a step"))?;
        let [u, v] = ms::in_frame(&to, on).map_err(ops_err("a wall's outline at a step"))?;
        Ok(Vec2::new(u, v))
    };
    let (o, x, y) = (place([0.0, 0.0])?, place([1.0, 0.0])?, place([0.0, 1.0])?);
    let read = |lp: &Loop2| loop_in(lp, o, x, y);
    Ok(p.shared.iter().map(|r| Region2 { outer: read(&r.outer).ccw(), holes: r.holes.iter().map(|h| read(h).ccw().reversed()).collect() }).collect())
}

/// A region boolean at a step, its refusal said of the wall of `faces`. What of `b` is nowhere near
/// `a` has no part in what the two share or in what is left of `a`, and isn't asked about: a plate
/// has many pads.
fn boolean(a: &[Region2], b: &[Region2], op: BoolOp, faces: [usize; 2]) -> Result<Vec<Region2>> {
    let near: Vec<Region2>;
    let b = if matches!(op, BoolOp::Intersect | BoolOp::Cut) {
        near = b.iter().filter(|r| a.iter().any(|x| !outlines_apart(&x.outer, &r.outer))).cloned().collect();
        near.as_slice()
    } else {
        b
    };
    match op {
        BoolOp::Intersect if b.is_empty() => return Ok(Vec::new()),
        BoolOp::Cut if b.is_empty() => return Ok(a.to_vec()),
        _ => {}
    }
    planar_regions_boolean(a, b, op, SLACK)
        .map_err(|e| stop_or(e, |e| DocError::Invalid(format!("midsurface: the steps of the wall of faces {faces:?}: {e}"))))
}

/// Whether `regions` are nothing but where two outlines touch: no piece is wider than the body's
/// own tolerance, however large the part is.
fn only_touch(regions: &[Region2], matching: f64) -> bool {
    undecided_area(regions, level_slack(matching)) <= 0.0
}

/// The pairs `chosen` with every other pair of `analysis` that one of their walls steps to: what a
/// sheet on one level runs through, whatever keeps those pairs from being built on their own.
/// Pairs with a face in `excluded`, and those of the faces of one of `left_out`, are left out. In the
/// analysis's order.
///
/// # Errors
/// A refusal of the kernel's; work that was stopped.
pub fn with_their_steps(body: &Body, analysis: &Analysis, chosen: Vec<Pair>, excluded: &[usize], left_out: &[[usize; 2]]) -> Result<Vec<Pair>> {
    let q = Query::of(body);
    let matching = edge_slack(body);
    let borders = borders_of(body, &q);
    let on = by_face(&analysis.pairs);
    let ways = ways_down(&q, &analysis.pairs, matching)?;
    let mut taken: Vec<bool> = analysis.pairs.iter().map(|p| chosen.iter().any(|c| c.faces == p.faces)).collect();
    let mut open: Vec<usize> = taken.iter().enumerate().filter(|(_, t)| **t).map(|(i, _)| i).collect();
    // The faces of the walls taken, and those that close one: each wall adds its own.
    let mine = || analysis.pairs.iter().zip(&taken).filter(|(_, t)| **t).map(|(p, _)| p);
    let mut built: HashSet<usize> = mine().flat_map(|p| p.faces).collect();
    let mut rims = rims_of(&q, &borders, mine(), matching);
    while let Some(i) = open.pop() {
        let Some(p) = analysis.pairs.get(i).filter(|p| can_step(p)) else { continue };
        for flat in p.faces {
            let more: Vec<(usize, &Pair, usize)> = on
                .get(&flat)
                .into_iter()
                .flatten()
                .filter(|j| taken.get(**j) == Some(&false))
                .filter_map(|j| analysis.pairs.get(*j).map(|r| (*j, r)))
                .filter(|(_, r)| !r.faces.iter().any(|f| excluded.contains(f)) && !left_out.iter().any(|two| r.is_of(*two)))
                .map(|(j, r)| (j, r, across(r, flat)))
                .filter(|(.., other)| !rims.contains(other))
                .collect();
            if more.is_empty() {
                continue;
            }
            // The faces of the walls being built stop the way, and so do those looked for.
            let from = across(p, flat);
            let mut held = built.clone();
            held.extend(more.iter().map(|(.., other)| *other));
            let (_, mut reached) = over_steps(&borders, from, flat, &held, &rims);
            for w in ways.iter().filter(|w| w.flat == flat && w.open(&borders, &held, &rims)) {
                if w.from == from {
                    reached.insert(w.to);
                } else if w.to == from {
                    reached.insert(w.from);
                }
            }
            for (j, r, _) in more.iter().filter(|(.., other)| reached.contains(other)) {
                if let Some(t) = taken.get_mut(*j) {
                    *t = true;
                    open.push(*j);
                    built.extend(r.faces);
                    rims.extend(rims_of(&q, &borders, std::iter::once(*r), matching));
                }
            }
        }
    }
    let mut out: Vec<Pair> = analysis.pairs.iter().zip(&taken).filter(|(_, t)| **t).map(|(p, _)| p.clone()).collect();
    out.extend(chosen.into_iter().filter(|c| !analysis.pairs.iter().any(|p| p.faces == c.faces)));
    Ok(out)
}

/// The pairs of `analysis` that the walls of `own`, a feature's on one level, step to and it doesn't
/// have, by their faces.
///
/// # Errors
/// As [`with_their_steps`].
pub fn left_out(body: &Body, analysis: &Analysis, own: &[Pair]) -> Result<Vec<[usize; 2]>> {
    let all = with_their_steps(body, analysis, own.to_vec(), &[], &[])?;
    Ok(all.iter().map(|p| p.faces).filter(|faces| !own.iter().any(|p| p.faces == *faces)).collect())
}

/// What a feature on one level was made without ([`left_out_by`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MadeWithout {
    /// The pairs its walls step to and it doesn't have, by their faces.
    pub pairs: Vec<[usize; 2]>,
    /// Whether one of its own pairs is no pair of the body any more: what that one's wall steps to
    /// isn't known.
    pub lost: bool,
}

/// [`left_out`] for a feature whose pairs are `points`, as stored, and whose largest thickness was
/// `limit`. `analysis` is of `opts`, limits the feature may not have had: where they keep one of its
/// pairs out, the body is read again with limits that all of them are within, for what a feature
/// was made without doesn't depend on what an edit asks for.
///
/// # Errors
/// As [`analyze`] and [`with_their_steps`].
pub fn left_out_by(body: &Body, analysis: &Analysis, opts: &Options, points: &[[[f64; 3]; 2]], limit: f64) -> Result<MadeWithout> {
    let own_in = |a: &Analysis| -> Vec<Pair> { points.iter().filter_map(|two| pairs_at(body, a, &[*two]).ok()).flatten().collect() };
    let missing = |a: &Analysis| -> Vec<[[f64; 3]; 2]> { points.iter().filter(|two| pairs_at(body, a, &[**two]).is_err()).copied().collect() };
    let out = missing(analysis);
    if out.is_empty() {
        return Ok(MadeWithout { pairs: left_out(body, analysis, &own_in(analysis))?, lost: false });
    }
    // Two parallel faces lie no further apart than a point of one and a point of the other.
    let apart = out.iter().filter(|two| two.iter().all(|at| face_at(body, *at).is_some())).map(|[a, b]| gap_between(*a, *b));
    let max_thickness = apart.fold(opts.max_thickness.max(limit), f64::max);
    let wide = analyze(body, &Options { min_thickness: 0.0, max_thickness, ..*opts })?;
    Ok(MadeWithout { pairs: left_out(body, &wide, &own_in(&wide))?, lost: !missing(&wide).is_empty() })
}

/// [`analyze`] with `opts`, whose largest thickness was suggested, not asked for (what
/// [`suggested_max_thickness`] gives for the walls alone), and that limit. When their steps are to
/// be built on, it is raised to the thickest one that a wall within it steps to, which would else be
/// left out as past it.
///
/// # Errors
/// As [`analyze`].
pub fn analyze_to_steps(body: &Body, opts: &Options) -> Result<(Analysis, f64)> {
    let analysis = analyze(body, opts)?;
    let probe = probe_max_thickness(body);
    if opts.steps == StepMode::Apart || opts.max_thickness >= probe || !may_be_thicker(body, &analysis, [opts.max_thickness, probe]) {
        return Ok((analysis, opts.max_thickness));
    }
    let wide = analyze(body, &Options { max_thickness: probe, ..*opts })?;
    let walls = wide.pairs.iter().filter(|p| p.confidence == Confidence::High && p.thickest <= opts.max_thickness).cloned().collect();
    let all = with_their_steps(body, &wide, walls, &[], &[])?;
    let limit = all.iter().map(|p| p.thickest).fold(opts.max_thickness, f64::max);
    if limit <= opts.max_thickness {
        return Ok((analysis, limit));
    }
    Ok((analyze(body, &Options { max_thickness: limit, ..*opts })?, limit))
}

/// Whether a wall of `analysis` can step to one with a thickness past the first of `limits` and
/// within the second: a face lies so far from one of its two, across it and turned away from it.
/// When none does, a scan that far finds no such wall.
fn may_be_thicker(body: &Body, analysis: &Analysis, limits: [f64; 2]) -> bool {
    let q = Query::of(body);
    let tol = (body.size() * 1e-6).max(1e-6);
    let flats: Vec<([f64; 3], [f64; 3])> =
        (0..body.face_count()).filter_map(|f| planar_face(body, &q, f, tol)).map(|(plane, out)| (array(plane.origin), array(out))).collect();
    analysis.pairs.iter().filter(|p| can_step(p)).any(|p| {
        let [up, down] = [p.mid.outward, p.mid.outward.map(|x| -x)];
        [(p.points[1], up), (p.points[0], down)].into_iter().any(|(from, away)| {
            flats.iter().any(|(at, out)| {
                let far = distance_along(*at, from, away);
                far > limits[0] - tol && far <= limits[1] + tol && same_direction(*out, away) && distance_along(*out, [0.0; 3], away) > 0.0
            })
        })
    })
}

/// Whether a wall of `pairs` steps from one of them to another.
///
/// # Errors
/// A refusal of the kernel's; work that was stopped.
pub fn any_step(body: &Body, pairs: &[Pair]) -> Result<bool> {
    Ok(!steps_of(body, &Query::of(body), pairs, edge_slack(body))?.is_empty())
}

/// `pairs` as a build makes its sheets of them when a step does what `how` says. A level with no
/// step left to place it at (a parameter made the wall one thickness) leaves the wall its own
/// mid-plane, and its sheet says so.
///
/// # Errors
/// A level off the wall, or measured from a flat side the wall does not have; a refusal of the
/// kernel's; work that was stopped.
pub(super) fn settle(body: &Body, pairs: &[Pair], how: StepMode) -> Result<Settled> {
    if how == StepMode::Apart {
        return Ok(Settled { pairs: pairs.to_vec(), links: Vec::new() });
    }
    let matching = edge_slack(body);
    let q = Query::of(body);
    let steps = steps_of(body, &q, pairs, matching)?;
    let both = on_both_sides(&q, pairs, matching)?;
    let mut settled = match how {
        StepMode::Level(at) if !steps.is_empty() => Settled { pairs: one_level(pairs, &steps, at, matching)?, links: Vec::new() },
        StepMode::Connected if !steps.is_empty() => connected(&q, pairs, steps, matching)?,
        StepMode::Level(Some(d)) => {
            let mut pairs = pairs.to_vec();
            let on = pairs.iter_mut().find(|p| can_step(p) && d >= 0.0 && d <= p.thickness + level_slack(matching));
            let Some(on) = on else {
                return Err(DocError::Invalid(format!("Midsurface: `level` {d} mm is outside the wall: none of the flat walls built is that thick")));
            };
            let why =
                if both.is_empty() { "its wall is one thickness and steps nowhere" } else { "no wall steps with a flat side to measure it from" };
            on.stepped.note = Some(format!("{NO_STEP}: {why}, so the sheet lies halfway through it"));
            Settled { pairs, links: Vec::new() }
        }
        _ => Settled { pairs: pairs.to_vec(), links: Vec::new() },
    };
    // Where a wall steps on both its sides, its sheets stay as they are: on one level they meet, else
    // the step between them is said.
    for ([i, j], level) in both {
        let (Some(p), Some(r)) = (pairs.get(i), pairs.get(j)) else { continue };
        let now = |x: &Pair| settled.pairs.iter().position(|s| s.faces == x.faces || s.stepped.through.contains(&x.faces));
        if let (Some(a), Some(b)) = (now(p), now(r))
            && a != b
        {
            let (by, why) = if level { (Between::Level, None) } else { (Between::Straight(Vec::new()), Some(BOTH)) };
            settled.links.push(Link { pairs: [a, b], faces: p.faces, by, flat: None, between: Vec::new(), why });
        }
    }
    Ok(settled)
}

/// Which pairs belong together: each names the first of its group.
struct Groups(Vec<usize>);

impl Groups {
    fn of(&self, i: usize) -> usize {
        let mut at = i;
        while let Some(up) = self.0.get(at).filter(|up| **up != at) {
            at = *up;
        }
        at
    }

    fn join(&mut self, i: usize, j: usize) {
        let (a, b) = (self.of(i), self.of(j));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }

    fn with(&self, first: usize) -> Vec<usize> {
        (0..self.0.len()).filter(|i| self.of(*i) == first).collect()
    }
}

/// `pairs` with each wall that steps made one pair on one level ([`StepMode::Level`]), in the place
/// of its first.
fn one_level(pairs: &[Pair], steps: &[Step], at: Option<f64>, matching: f64) -> Result<Vec<Pair>> {
    // One sheet each: the pairs that step to one another.
    let mut sheets = Groups((0..pairs.len()).collect());
    for s in steps {
        sheets.join(s.pairs[0], s.pairs[1]);
    }
    // One level each: those, and the pieces another wall splits a wall in (one face and one
    // thickness in common), so that both sides of a rib stay in one plane.
    let mut walls = Groups(sheets.0.clone());
    for list in by_face(pairs).values() {
        for (k, i) in list.iter().enumerate() {
            for j in list.iter().skip(k + 1) {
                if let (Some(p), Some(r)) = (pairs.get(*i), pairs.get(*j))
                    && (p.thickness - r.thickness).abs() <= level_slack(matching)
                {
                    walls.join(*i, *j);
                }
            }
        }
    }
    let mut out: Vec<(usize, Pair)> = Vec::new();
    for first in (0..pairs.len()).filter(|i| walls.of(*i) == *i) {
        let all = walls.with(first);
        if !steps.iter().any(|s| all.contains(&s.pairs[0])) {
            out.extend(all.iter().filter_map(|i| pairs.get(*i).map(|p| (*i, p.clone()))));
            continue;
        }
        let members: Vec<&Pair> = all.iter().filter_map(|i| pairs.get(*i)).collect();
        let flats: Vec<(&Pair, [f64; 3])> = steps
            .iter()
            .filter(|s| all.contains(&s.pairs[0]))
            .filter_map(|s| pairs.get(s.pairs[0]).map(|p| (p, s.flat)))
            .filter_map(|(p, flat)| p.faces.iter().position(|f| *f == flat).and_then(|k| p.points.get(k)).map(|at| (p, *at)))
            .collect();
        let (main, level) = level_of(&members, &flats, at, matching)?;
        for sheet in all.iter().copied().filter(|i| sheets.of(*i) == *i) {
            let mine: Vec<&Pair> = sheets.with(sheet).into_iter().filter_map(|i| pairs.get(i)).collect();
            if let Some(p) = through(&mine, steps, pairs, main, level, matching)? {
                out.push((sheet, p));
            }
        }
    }
    out.sort_by_key(|(i, _)| *i);
    Ok(out.into_iter().map(|(_, p)| p).collect())
}

/// The main thickness of the wall of `members`, and a point of the level its sheet lies on. `flats`:
/// a pair at each step, with a point of its flat side.
fn level_of(members: &[&Pair], flats: &[(&Pair, [f64; 3])], at: Option<f64>, matching: f64) -> Result<(f64, [f64; 3])> {
    let bad = |m: String| DocError::Invalid(format!("Midsurface: {m}"));
    let Some(lead) = members.first() else { return Err(bad("a wall that steps has no faces".into())) };
    // What the sheets on each level cover together: its place, its thickness, a point of it, area.
    let mut levels: Vec<(f64, f64, [f64; 3], f64)> = Vec::new();
    for p in members {
        let place = distance_along(p.mid.point, lead.mid.point, lead.mid.outward);
        match levels.iter_mut().find(|(h, t, ..)| (h - place).abs() <= level_slack(matching) && (t - p.thickness).abs() <= level_slack(matching)) {
            Some((.., area)) => *area += p.overlap_area,
            None => levels.push((place, p.thickness, p.mid.point, p.overlap_area)),
        }
    }
    // Areas as near as the outlines are read are the same: then the thinner wall, whose material
    // runs on under the other.
    let most = levels.iter().map(|(.., area)| *area).fold(0.0, f64::max);
    let main = levels.iter().filter(|(.., area)| *area >= most * (1.0 - 1e-6)).min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((_, thickness, point, _)) = main.copied() else { return Err(bad("a wall that steps has no level".into())) };
    let Some(d) = at else { return Ok((thickness, point)) };
    let faces: Vec<[usize; 2]> = members.iter().map(|p| p.faces).collect();
    // Where the flat side lies over the first pair's mid-plane, and which way the wall lies from it:
    // one plane, in as many faces as other walls split it into, or there is none.
    let height = |at: [f64; 3]| distance_along(at, lead.mid.point, lead.mid.outward);
    let sides: Vec<(f64, bool)> = flats.iter().map(|(p, at)| (height(*at), height(p.mid.point) > height(*at))).collect();
    let flat = sides.first().copied().filter(|(h, up)| sides.iter().all(|(g, to)| (g - h).abs() <= level_slack(matching) && to == up));
    let Some((flat, up)) = flat else {
        return Err(bad(format!(
            "the wall of faces {faces:?} steps on both sides, so it has no flat side to measure `level` from: leave `level` out for its main wall's own"
        )));
    };
    let thickest = members.iter().map(|p| p.thickness).fold(0.0, f64::max);
    if !(d >= 0.0 && d <= thickest + level_slack(matching)) {
        return Err(bad(format!("`level` {d} mm is outside the wall of faces {faces:?}: from its flat side it is {thickest} mm thick at most")));
    }
    Ok((thickness, moved(lead.mid.point, lead.mid.outward, if up { flat + d } else { flat - d })))
}

/// One pair for `mine`, pairs that step to one another, on the level through `level`: the largest
/// of them on the wall's `main` thickness (or, with none, the largest), carried through the others.
fn through(mine: &[&Pair], steps: &[Step], pairs: &[Pair], main: f64, level: [f64; 3], matching: f64) -> Result<Option<Pair>> {
    let on_main = |p: &Pair| (p.thickness - main).abs() <= level_slack(matching);
    let base = mine.iter().max_by(|a, b| on_main(a).cmp(&on_main(b)).then(a.overlap_area.total_cmp(&b.overlap_area)));
    let Some(base) = base.copied() else { return Ok(None) };
    let mut one = base.clone();
    one.mid.point = level;
    one.thickness_origin = level;
    if mine.len() == 1 {
        return Ok(Some(one));
    }
    for p in mine.iter().filter(|p| p.faces != base.faces) {
        let theirs = regions_in(p, &base.frame)?;
        // What a pad stands on is covered already, exactly.
        if !only_touch(&boolean(&theirs, &one.shared, BoolOp::Cut, base.faces)?, matching) {
            one.shared = boolean(&one.shared, &theirs, BoolOp::Union, base.faces)?;
        }
        not_filled(&mut one, &theirs, matching)?;
        // Each of its faces carries on the one of the base's on the same side.
        for f in p.faces.iter().zip(&p.points).filter(|(f, _)| !base.faces.contains(f)) {
            let height = |at: [f64; 3]| distance_along(at, base.mid.point, base.mid.outward);
            let side = usize::from(height(*f.1) < height(p.mid.point));
            if let Some(list) = one.stepped.also.get_mut(side).filter(|l| !l.contains(f.0)) {
                list.push(*f.0);
            }
        }
        one.stepped.through.push(p.faces);
        one.thinnest = one.thinnest.min(p.thinnest);
        one.thickest = one.thickest.max(p.thickest);
    }
    let own = |s: &&Step| s.pairs.iter().all(|i| pairs.get(*i).is_some_and(|p| mine.iter().any(|m| m.faces == p.faces)));
    let frame = frame_of(&base.frame);
    for s in steps.iter().filter(own) {
        // Where a step leans, the wall runs on between its two edges.
        for run in &s.straight {
            let mut flat = Vec::new();
            for at in run.on.into_iter().flatten() {
                flat.push(ms::onto_plane(&one.mid, at).map_err(ops_err("a step on its wall's level"))?);
            }
            let [a0, a1, b0, b1] = flat[..] else { continue };
            // However narrow it is: the edges are the body's own, not the joints'.
            let Some((_, corners)) = face_between([a0, a1], [b0, b1], level_slack(matching)) else { continue };
            let mut outline = Vec::new();
            for c in corners {
                let [u, v] = ms::in_frame(&frame, c).map_err(ops_err("a step on its wall's level"))?;
                outline.push(Vec2::new(u, v));
            }
            let strip = [Region2 { outer: Loop2::polygon(&outline).ccw(), holes: Vec::new() }];
            if !only_touch(&boolean(&strip, &one.shared, BoolOp::Cut, base.faces)?, matching) {
                one.shared = boolean(&one.shared, &strip, BoolOp::Union, base.faces)?;
            }
        }
        // A step with an edge that nothing straight or square leads on from is left open there, and
        // so is one over a thickness that isn't built.
        if !s.ledge && (s.square || s.loose.is_none()) {
            let fresh: Vec<usize> = s.between.iter().filter(|f| !one.stepped.between.contains(f)).copied().collect();
            one.stepped.between.extend(fresh);
        }
    }
    one.overlap_area = one.shared.iter().map(|r| r.area()).sum();
    let elsewhere: Vec<String> =
        mine.iter().filter(|p| p.faces != base.faces).map(|p| format!("{:.3} mm at faces {:?}", p.thickness, p.faces)).collect();
    let apart =
        if one.shared.len() > base.shared.len() { "; it is in pieces, as a step between them follows a curve or is no straight run" } else { "" };
    // A recess, or a lap onto the other side, can leave the level in the air.
    let off = |p: &Pair| distance_along(level, p.mid.point, p.mid.outward).abs() > 0.5 * p.thickness + level_slack(matching);
    let outside: Vec<[usize; 2]> = mine.iter().filter(|p| off(p)).map(|p| p.faces).collect();
    let outside = if outside.is_empty() { String::new() } else { format!("; at faces {outside:?} it lies outside the wall") };
    one.stepped.note = Some(format!(
        "{ONE_LEVEL} where the wall steps in thickness, and carries {:.3} mm: the wall is {}{apart}{outside}",
        one.thickness,
        elsewhere.join(", ")
    ));
    Ok(Some(one))
}

/// `pairs` each covering its own part of its wall once, and how their sheets are connected
/// ([`StepMode::Connected`]). A step that is not connected leaves both its sheets as they are apart.
///
/// # Errors
/// A refusal of the kernel's; work that was stopped.
fn connected(q: &Query, pairs: &[Pair], steps: Vec<Step>, matching: f64) -> Result<Settled> {
    let mut pairs = pairs.to_vec();
    let mut links = Vec::new();
    // What each step runs round, found before any is cut out.
    let mut round: Vec<Option<Opening>> = Vec::new();
    for s in &steps {
        round.push(opening_round(q, &pairs, s, matching)?);
    }
    for (s, round) in steps.into_iter().zip(round) {
        // The wall without what the pad covers: what is asked below is asked of it, and it takes
        // the wall's place only where the step is made.
        let mut less: Option<(usize, Pair)> = None;
        if let Some(Opening { wall, cut: Some(cut), .. }) = &round
            && let Some(p) = pairs.get(*wall).filter(|p| !p.stepped.cut.contains(cut))
        {
            let mut p = p.clone();
            cut_out(&mut p, cut, matching)?;
            less = Some((*wall, p));
        }
        let with_it = |n: usize| less.as_ref().filter(|(wall, _)| *wall == n).map(|(_, p)| p).or_else(|| pairs.get(n));
        let [i, j] = s.pairs;
        let (Some(p), Some(r)) = (with_it(i), with_it(j)) else { continue };
        let theirs = regions_in(r, &p.frame)?;
        let flat = Some((s.flat, flat_plane(p, s.flat)));
        let none = || Between::Straight(Vec::new());
        let (by, why) = if round.as_ref().is_some_and(|o| o.cut.is_none()) {
            (none(), Some(FOOT))
        } else if s.ledge {
            (none(), Some(LEDGE))
        } else if !only_touch(&boolean(&p.shared, &theirs, BoolOp::Intersect, p.faces)?, matching) {
            (none(), Some(OVERLAP))
        } else if let Some(Opening { wall, pad, cut: Some(opening), whole: true }) = round {
            let (Some(under), Some(on)) = (with_it(wall), with_it(pad)) else { continue };
            let origin = ms::onto_plane(&under.mid, array(under.frame.origin)).map_err(ops_err("a step's level"))?;
            let plane = Plane { origin: vec3(origin), x: under.frame.x, y: under.frame.y };
            (Between::Round(plane, opening.outer, height_over(&plane, on.mid.point)), None)
        } else {
            (Between::Straight(s.straight), s.loose)
        };
        if !matches!(&by, Between::Straight(runs) if runs.is_empty()) {
            if let Some((wall, p)) = less
                && let Some(slot) = pairs.get_mut(wall)
            {
                *slot = p;
            }
            for n in s.pairs {
                if let Some(p) = pairs.get_mut(n) {
                    p.stepped.over.extend(&s.between);
                }
            }
        }
        links.push(Link { pairs: s.pairs, faces: s.others, by, flat, between: s.between, why });
    }
    Ok(Settled { pairs, links })
}

/// What of a wall a pad or recess on it covers, where the wall's sheet is filled over.
struct Opening {
    /// The wall's pair and the pad's or recess's.
    wall: usize,
    pad: usize,
    /// The part of the wall's sheet that the pad's takes the place of, in the wall's frame. `None`
    /// when it could not be told from what else is filled over there (a rib's foot against a pad
    /// with leaning sides).
    cut: Option<Region2>,
    /// Whether the step is square and runs all the way round it, with no other thickness in it.
    whole: bool,
}

/// The [`Opening`] step `s` runs round, when one of its two pairs is filled over where the other
/// lies. What is filled over may be more than the pad: a rib that touches it has its foot there.
fn opening_round(q: &Query, pairs: &[Pair], s: &Step, matching: f64) -> Result<Option<Opening>> {
    let [i, j] = s.pairs;
    let [ours, theirs] = &s.edges;
    for (wall, pad, foot, top) in [(i, j, ours, theirs), (j, i, theirs, ours)] {
        let (Some(under), Some(on)) = (pairs.get(wall), pairs.get(pad)) else { continue };
        let covered = regions_in(on, &under.frame)?;
        for opening in &under.filled {
            let one = std::slice::from_ref(opening);
            if only_touch(&boolean(one, &covered, BoolOp::Intersect, under.faces)?, matching) {
                continue;
            }
            // The step's own edges on the wall bound it; or, the step being square, the pad's sheet
            // covers what the pad stands on.
            let cut = if runs_along(q, under, &opening.outer, foot, level_slack(matching))? {
                Some(opening.clone())
            } else if s.square && covered.len() == 1 && only_touch(&boolean(&covered, one, BoolOp::Cut, under.faces)?, matching) {
                covered.first().cloned()
            } else {
                None
            };
            let whole = match &cut {
                Some(c) => {
                    s.square
                        && runs_along(q, under, &c.outer, top, level_slack(matching))?
                        && !another_beside(pairs, s, (under, c), &covered, matching)?
                }
                None => false,
            };
            return Ok(Some(Opening { wall, pad, cut, whole }));
        }
    }
    Ok(None)
}

/// Whether a third thickness of the wall stands in the opening `cut` of pair `under`'s sheet beside
/// what the pad's sheet has `covered` of it: a block flush with the side of a pad that goes round
/// it. The pad's edges either side of it are on one line, and [`runs_along`] doesn't look between
/// them, as a rib may stand there; but the step from the wall to the pad stops at the block.
fn another_beside(pairs: &[Pair], s: &Step, (under, cut): (&Pair, &Region2), covered: &[Region2], matching: f64) -> Result<bool> {
    let solid = |r: &Region2| Region2 { outer: r.outer.ccw(), holes: Vec::new() };
    let pad: Vec<Region2> = covered.iter().map(solid).collect();
    let rest = boolean(&[solid(cut)], &pad, BoolOp::Cut, under.faces)?;
    if only_touch(&rest, matching) {
        return Ok(false);
    }
    for (_, other) in pairs.iter().enumerate().filter(|(n, p)| !s.pairs.contains(n) && can_step(p) && p.faces.contains(&s.flat)) {
        if !only_touch(&boolean(&rest, &regions_in(other, &under.frame)?, BoolOp::Intersect, under.faces)?, matching) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether every side of `outline`, in pair `p`'s frame, lies along the body's `edges`, seen on the
/// pair's mid-plane: a straight side along straight ones that reach both its ends, a curved one by
/// its middle.
fn runs_along(q: &Query, p: &Pair, outline: &Loop2, edges: &[usize], slack: f64) -> Result<bool> {
    let frame = frame_of(&p.frame);
    let on = |at: Vec2| -> Result<[f64; 3]> {
        let there = ms::from_frame(&frame, [at.x, at.y]).map_err(ops_err("an outline at a step"))?;
        ms::onto_plane(&p.mid, there).map_err(ops_err("an outline at a step"))
    };
    let (mut lines, mut curves) = (Vec::new(), Vec::new());
    for e in edges {
        match straight(q, *e, &p.mid)? {
            Some(line) => lines.push(line),
            None => curves.extend(seen(q, *e, &p.mid, 64)?),
        }
    }
    for s in &outline.segs {
        let found = if matches!(s, Seg2::Line { .. }) {
            let side = [on(s.start())?, on(s.end())?];
            together(side[0], side[1], slack) || spanned_by(side, &lines, slack)
        } else {
            let middle = on(s.point_at(0.5))?;
            curves.iter().any(|c| on_curve(c, middle, slack))
        };
        if !found {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Takes `regions` from what `p`'s sheet is said to be filled over: another thickness of its wall
/// stands there. What else is filled over stays so, as a rib's foot beside a pad.
fn not_filled(p: &mut Pair, regions: &[Region2], matching: f64) -> Result<()> {
    let mut left = Vec::new();
    let mut taken = 0.0;
    for f in &p.filled {
        let own = std::slice::from_ref(f);
        let both = boolean(own, regions, BoolOp::Intersect, p.faces)?;
        if only_touch(&both, matching) {
            left.push(f.clone());
            continue;
        }
        taken += both.iter().map(|r| r.area()).sum::<f64>();
        left.extend(boolean(own, regions, BoolOp::Cut, p.faces)?.into_iter().filter(|r| !only_touch(std::slice::from_ref(r), matching)));
    }
    p.filled = left;
    p.filled_over = if p.filled.is_empty() { 0.0 } else { (p.filled_over - taken).max(0.0) };
    Ok(())
}

/// Takes `cut`, some of what `p`'s sheet is filled over, out of the sheet.
fn cut_out(p: &mut Pair, cut: &Region2, matching: f64) -> Result<()> {
    let one = std::slice::from_ref(cut);
    // Clear of the sheet's outline and its other holes, its own outline is the hole's, exactly.
    let mut inside = None;
    for (k, r) in p.shared.iter().enumerate() {
        if only_touch(&boolean(one, std::slice::from_ref(r), BoolOp::Cut, p.faces)?, matching)
            && cut.outer.segs.iter().all(|s| clear_of_edges(r, s.start(), matching))
        {
            inside = Some(k);
        }
    }
    let faces = p.faces;
    if let Some(r) = inside.and_then(|k| p.shared.get_mut(k)) {
        // A bore through the pad is a hole of the sheet already, and now lies in this one.
        let solid = [Region2 { outer: cut.outer.ccw(), holes: Vec::new() }];
        let mut holes = Vec::new();
        for h in &r.holes {
            let hole = [Region2 { outer: h.ccw(), holes: Vec::new() }];
            if only_touch(&boolean(&hole, &solid, BoolOp::Intersect, faces)?, matching) {
                holes.push(h.clone());
            }
        }
        holes.push(cut.outer.ccw().reversed());
        r.holes = holes;
    } else {
        p.shared = boolean(&p.shared, one, BoolOp::Cut, faces)?;
    }
    not_filled(p, one, matching)?;
    p.stepped.cut.push(cut.clone());
    Ok(())
}

/// A flat face to make at a step: its plane, its corners, the sheets it joins and their flat side.
struct Riser {
    pair: usize,
    /// The faces of the sheet on the other side of the step.
    theirs: [usize; 2],
    flat: Option<(usize, OutwardPlane)>,
    plane: Plane,
    corners: [[f64; 3]; 4],
    /// Whether the wall ends at each of its two ends ([`Run::closed`]).
    closed: [bool; 2],
}

/// The faces between the levels of `links`, as sheets of their own after those `built`: each on
/// the two sheets' edges as the joints left them (`before`: the sheets as they were made). The
/// sheets' sides are cut where such a face ends partway along one, so that the two have an edge in
/// common, and so are the faces' own sides, where three thicknesses meet at a point. An opening's
/// sides stay whole here: the sewing cuts them. A step not connected, or not all along, is said on
/// its first pair's sheet.
///
/// # Errors
/// A refusal of the kernel's to make a face; work that was stopped.
pub(super) fn connect(q: &Query, built: &mut Vec<(usize, Sheet)>, before: &[(usize, Sheet)], links: Vec<Link>, matching: f64) -> Result<()> {
    let blank = |i: usize, faces: [usize; 2], thickness: f64| {
        let sheet = Sheet {
            body: None,
            faces,
            thickness,
            corners: Vec::new(),
            outline: Loop2::default(),
            curved: true,
            collapsed: false,
            normal: [0.0; 3],
            frame: Plane::XY,
            holes: Vec::new(),
            notes: Vec::new(),
            stepped: Stepped::default(),
        };
        (i, sheet)
    };
    let mut faces: Vec<(usize, Sheet)> = Vec::new();
    let mut risers: Vec<(usize, Riser)> = Vec::new();
    for link in links {
        let [i, j] = link.pairs;
        let live = |n: usize| built.iter().find(|(m, s)| *m == n && !s.collapsed).map(|(_, s)| s);
        let (Some(a), Some(b)) = (live(i), live(j)) else { continue };
        let thickness = 0.5 * (a.thickness + b.thickness);
        let theirs = b.faces;
        let mut why = link.why;
        let mut cuts: Vec<Vec<[f64; 3]>> = Vec::new();
        match &link.by {
            Between::Level => {
                cuts.extend(built.iter().filter(|(m, s)| (*m == i || *m == j) && !s.curved && !s.collapsed).map(|(_, s)| s.corners.clone()))
            }
            Between::Round(plane, outline, height) => {
                let what = |e: KernelError| stop_or(e, |e| DocError::Invalid(format!("midsurface: the step between faces {:?}: {e}", link.faces)));
                let (_, mut sheet) = blank(i, link.faces, thickness);
                sheet.body = Some(extrude_sheet(plane, std::slice::from_ref(&outline.segs), 0.0, *height).map_err(what)?);
                faces.push((i, sheet));
            }
            Between::Straight(runs) => {
                // An edge where pair `n`'s sheets have it now.
                let now = |n: usize, edge: [[f64; 3]; 2]| {
                    let was: Vec<&Sheet> = before.iter().filter(|(m, s)| *m == n && !s.curved).map(|(_, s)| s).collect();
                    let own = was.iter().find(|s| edge_after(edge, &s.corners, &[], matching).is_none()).map_or(&[][..], |s| s.corners.as_slice());
                    built
                        .iter()
                        .filter(|(m, s)| *m == n && !s.collapsed)
                        .find_map(|(_, s)| edge_after(edge, own, if s.curved { &[] } else { s.corners.as_slice() }, matching))
                };
                for Run { on: [on_a, on_b], own, closed } in runs {
                    // A joint may have moved the end of one edge and not of the other.
                    let made = now(i, *on_a)
                        .zip(now(j, *on_b))
                        .and_then(|(p, r)| stretch_between(p, r, *own, level_slack(matching)))
                        .and_then(|[p, r]| face_between(p, r, level_slack(matching)));
                    let Some((plane, corners)) = made else {
                        why = why.or(Some(SHORT));
                        continue;
                    };
                    cuts.push(corners.to_vec());
                    risers.push((faces.len(), Riser { pair: i, theirs, flat: link.flat, plane, corners, closed: *closed }));
                    faces.push(blank(i, link.faces, thickness));
                }
            }
        }
        for at in &cuts {
            for (_, sheet) in built.iter_mut().filter(|(m, s)| (*m == i || *m == j) && !s.curved && !s.collapsed) {
                sheet.corners = cut_at(&sheet.corners, at, matching);
            }
        }
        let Some((_, sheet)) = built.iter_mut().find(|(m, s)| *m == i && !s.collapsed) else { continue };
        match why {
            Some(why) => say(sheet, not_all_along(theirs, why)),
            // Only a step made whole stands for the faces it is made of.
            None => sheet.stepped.between.extend(link.between),
        }
    }
    // The flat faces, each cut where another's corner lies on its side.
    let ends: Vec<[f64; 3]> = risers.iter().flat_map(|(_, r)| r.corners).collect();
    for (at, riser) in &risers {
        let Some((_, sheet)) = faces.get_mut(*at) else { continue };
        sheet.corners = cut_at(&riser.corners, &ends, matching);
        let region = Region2 { outer: Loop2::polygon(&distinct_corners(&frame_of(&riser.plane), &sheet.corners)?), holes: Vec::new() };
        let step = sheet.faces;
        let what = |e: KernelError| stop_or(e, |e| DocError::Invalid(format!("midsurface: the step between faces {step:?}: {e}")));
        sheet.body = Some(patch_region(&riser.plane, &region).map_err(what)?);
    }
    say_open_ends(q, built, &faces, &risers, matching)?;
    built.extend(faces);
    Ok(())
}

/// The note of a step not connected, or not all along, to the sheet of faces `theirs`.
fn not_all_along(theirs: [usize; 2], why: &str) -> String {
    format!("a joint with the sheet of faces {theirs:?} was not made all along the step between them: {why}")
}

/// Says each flat face at a step (`risers`, with their places in `faces`) that ends inside its wall
/// with an edge that no other sheet has: a gap, where another thickness was not connected. At the
/// wall's own edge there is nothing to meet, also where the wall ends in a slope and the flat side
/// runs on under it.
fn say_open_ends(q: &Query, built: &mut [(usize, Sheet)], faces: &[(usize, Sheet)], risers: &[(usize, Riser)], matching: f64) -> Result<()> {
    let sides = |corners: &[[f64; 3]]| -> Vec<[[f64; 3]; 2]> {
        let next = corners.iter().skip(1).chain(corners.first());
        corners.iter().zip(next).map(|(a, b)| [*a, *b]).collect()
    };
    let one = |a: &[[f64; 3]; 2], b: &[[f64; 3]; 2]| {
        let same = |c: [f64; 3], d: [f64; 3]| together(a[0], c, matching) && together(a[1], d, matching);
        same(b[0], b[1]) || same(b[1], b[0])
    };
    let made: Vec<Vec<[[f64; 3]; 2]>> = faces.iter().map(|(_, s)| sides(&s.corners)).collect();
    let mut open: Vec<(usize, String)> = Vec::new();
    for (at, riser) in risers {
        let (Some((flat, plane)), Some(own)) = (riser.flat, made.get(*at)) else { continue };
        let [a0, a1, b1, b0] = riser.corners;
        let on = |edge: [[f64; 3]; 2], s: &[[f64; 3]; 2]| s.iter().all(|p| on_line(edge, *p, matching));
        let along = |s: &[[f64; 3]; 2]| on([a0, a1], s) || on([b0, b1], s);
        let ends = |s: &[[f64; 3]; 2]| (riser.closed[0] && on([a0, b0], s)) || (riser.closed[1] && on([a1, b1], s));
        for side in own.iter().filter(|s| !along(s) && !ends(s) && !together(s[0], s[1], matching)) {
            let met = made.iter().enumerate().any(|(n, other)| n != *at && other.iter().any(|x| one(side, x)))
                || built.iter().any(|(_, s)| !s.curved && !s.collapsed && sides(&s.corners).iter().any(|x| one(side, x)));
            if met {
                continue;
            }
            let mut inside = true;
            for p in side {
                let on = ms::onto_plane(&plane, *p).map_err(ops_err("the end of a step"))?;
                inside = inside && within_face(q, flat, on, matching);
            }
            if inside {
                open.push((riser.pair, not_all_along(riser.theirs, OPEN_END)));
            }
        }
    }
    for (pair, note) in open {
        if let Some((_, sheet)) = built.iter_mut().find(|(m, s)| *m == pair && !s.collapsed) {
            say(sheet, note);
        }
    }
    Ok(())
}

/// Whether `at` lies on face `f`, off its edges.
fn within_face(q: &Query, f: usize, at: [f64; 3], matching: f64) -> bool {
    let at = vec3(at);
    q.face_contains(f, at, matching) && face_edges(q, f).into_iter().all(|e| q.edge_distance(e, at, matching).is_none_or(|d| d > matching))
}
