//! What the sheet of a wall that steps in thickness does at each step ([`StepMode`], #32886).
//!
//! A wall that steps is several flat pairs with one face in common, its flat side: their other
//! faces stand at different distances from it, each reached from the next over faces that hold no
//! wall being built and do not border the flat side (a face that borders it closes the wall). That
//! is a [`Step`], read from the body's faces and edges, not from distances or areas. The pairs are
//! settled before any sheet is made ([`settle`]): on one level, the pairs of a wall become one;
//! connected, each keeps its own level and covers its own part once. The build then joins them to
//! the other walls as it joins any pair, and the faces between the levels are made last, on the
//! sheets as the joints left them ([`connect`]).

use std::collections::{BTreeMap, VecDeque};

use cad_geom::level_change::{
    as_one, common_stretch, cut_at, edge_after, face_between, height_over, loop_in, moved, on_curve, on_line, same_curve, side_by_side, spanned_by,
    together,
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

impl StepMode {
    /// The most of a wall's sheet that patches on it may cover for them to be the wall's steps, not
    /// other walls competing with it: a twentieth ([`PATCH_SHARE`]) until the caller has said what
    /// a step does, and then any.
    pub(super) fn patch_share(self) -> f64 {
        if self == StepMode::Apart { PATCH_SHARE } else { 1.0 }
    }
}

/// What a pair, and the sheet made of it, takes in of the steps of its wall.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Stepped {
    /// The faces that carry the pair's first and second face on at other distances.
    pub(super) also: [Vec<usize>; 2],
    /// The pairs its sheet runs through on its own level, by their faces.
    pub(super) through: Vec<[usize; 2]>,
    /// The faces between its level and the others'.
    pub(super) between: Vec<usize>,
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

/// How the note of a sheet whose wall has no step left for a level starts: told as well.
pub(super) const NO_STEP: &str = "its wall is one thickness";

/// The slack of the region booleans here (mm), as the joints' own ([`split_at_steps`]).
const SLACK: f64 = 1e-7;

/// Why the two sheets at a step are not connected.
const CURVED: &str = "part of the step follows a curve, and only a square step round a whole pad or recess is connected along one yet";
const UNMATCHED: &str = "part of the step has no edge across from it";
const FOOT: &str = "something else stands against the step, and what of the wall the pad alone covers could not be told";
const LEDGE: &str = "another thickness between the two is not built";
const OVERLAP: &str = "the two sheets cover some of the same wall";
const SHORT: &str = "the joints with other walls left no edge along the step";

/// Two flat pairs one wall steps between.
struct Step {
    /// The face they share: the flat side, or the piece of it on one side of another wall.
    flat: usize,
    /// The pairs, the lower index first, and each one's face that is not the flat side.
    pairs: [usize; 2],
    others: [usize; 2],
    /// The faces the step is made of.
    between: Vec<usize>,
    /// Its straight runs: an edge of each pair's own face, one across from the other.
    straight: Vec<[[[f64; 3]; 2]; 2]>,
    /// The edges of each pair's own face along the step.
    edges: [Vec<usize>; 2],
    /// Whether every edge of the two faces along the step is square across from one of the other's.
    square: bool,
    /// Why an edge along the step has no straight run across from it, when one has none.
    loose: Option<&'static str>,
    /// Whether one of its faces is a level of its own, parallel to the wall.
    ledge: bool,
}

/// How the sheets of two pairs are connected at a step.
pub(super) struct Link {
    pub(super) pairs: [usize; 2],
    faces: [usize; 2],
    by: Between,
    /// Why some of the step is not connected.
    why: Option<&'static str>,
}

enum Between {
    /// A flat face between each two edges.
    Straight(Vec<[[[f64; 3]; 2]; 2]>),
    /// The outline of the opening the step runs round, on the first level's plane, carried the
    /// height to the second's.
    Round(Plane, Loop2, f64),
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
        let half = 0.5 * p.thickest + matching;
        let between = |f: usize| {
            p.round.is_some()
                || edge_points(q, f).is_some_and(|points| points.iter().all(|at| distance_along(*at, p.mid.point, p.mid.outward).abs() <= half))
        };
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
/// over faces that hold none of the pairs and do not border the shared one.
fn steps_of(body: &Body, q: &Query, pairs: &[Pair], matching: f64) -> Result<Vec<Step>> {
    let on = by_face(pairs);
    let shared: Vec<(usize, &Vec<usize>)> = on.iter().filter(|(_, l)| l.len() > 1).map(|(f, l)| (*f, l)).collect();
    if shared.is_empty() {
        return Ok(Vec::new());
    }
    let borders = borders_of(body, q);
    let held: HashSet<usize> = pairs.iter().flat_map(|p| p.faces).collect();
    let rims = rims_of(q, &borders, pairs.iter(), matching);
    let mut out = Vec::new();
    for (flat, list) in shared {
        let walls: Vec<(usize, &Pair, usize)> = list.iter().filter_map(|i| pairs.get(*i).map(|p| (*i, p, across(p, flat)))).collect();
        let reach: Vec<_> = walls.iter().map(|(_, _, other)| over_steps(&borders, *other, flat, &held, &rims)).collect();
        for (a, ((i, p, pf), (from_p, to))) in walls.iter().zip(&reach).enumerate() {
            for ((j, r, rf), (from_r, _)) in walls.iter().zip(&reach).skip(a + 1) {
                if !to.contains(rf) || (p.thickness - r.thickness).abs() <= level_slack(matching) {
                    continue;
                }
                let mut between: Vec<usize> = from_p.intersection(from_r).copied().collect();
                between.sort_unstable();
                out.push(step_between(q, flat, [(*i, *p, *pf), (*j, *r, *rf)], between, matching)?);
            }
        }
    }
    Ok(out)
}

/// The step between two pairs (each with its index and its own face) over the faces `between`.
fn step_between(q: &Query, flat: usize, [(i, p, pf), (j, r, rf)]: [(usize, &Pair, usize); 2], between: Vec<usize>, matching: f64) -> Result<Step> {
    // The edges of a pair's own face along the step, where the pair's sheet has them: another wall
    // standing on the flat side splits it, and each pair then has only its part of the step.
    let along = |p: &Pair, f: usize| -> Result<Vec<usize>> {
        let loops = loops_on_level(p, matching)?;
        let mut out = Vec::new();
        for e in face_edges(q, f).into_iter().filter(|e| over_edge(q, *e, f).is_some_and(|g| between.contains(&g))) {
            if straight(q, e, &p.mid)?.is_none_or(|edge| part_on(edge, &loops, matching).is_some()) {
                out.push(e);
            }
        }
        Ok(out)
    };
    let (ours, theirs) = (along(p, pf)?, along(r, rf)?);
    // Each edge of ours with those of theirs it runs beside, over the straight edges between.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for e in &ours {
        let (Some(here), Some(first)) = (straight(q, *e, &p.mid)?, over_edge(q, *e, pf)) else { continue };
        let mut met = HashSet::from([first]);
        let mut open = VecDeque::from([first]);
        while let Some(f) = open.pop_front() {
            for other in face_edges(q, f).into_iter().filter(|x| x != e) {
                let Some(g) = over_edge(q, other, f) else { continue };
                if g != rf && (!between.contains(&g) || met.contains(&g)) {
                    continue;
                }
                if !straight(q, other, &p.mid)?.is_some_and(|there| side_by_side(here, there, matching)) {
                    continue;
                }
                if g == rf {
                    if theirs.contains(&other) && !runs.contains(&(*e, other)) {
                        runs.push((*e, other));
                    }
                } else {
                    met.insert(g);
                    open.push_back(g);
                }
            }
        }
    }
    let mut lines = Vec::new();
    let (our_loops, their_loops) = (loops_on_level(p, matching)?, loops_on_level(r, matching)?);
    for (e, other) in &runs {
        let (Some(a), Some(b)) = (straight(q, *e, &p.mid)?, straight(q, *other, &r.mid)?) else { continue };
        let (Some(a), Some(b)) = (part_on(a, &our_loops, matching), part_on(b, &their_loops, matching)) else { continue };
        // One edge across from several: each run is only as long as what the two have in common.
        let alone = runs.iter().filter(|(x, y)| x == e || y == other).count() == 1;
        lines.extend(if alone { Some([a, b]) } else { common_stretch(a, b) });
    }
    // Square: each edge of either across one face from an edge that lies on it, seen on the wall.
    let faces_it = |e: usize, f: usize, to: usize| -> Result<bool> {
        let (Some(side), Some(here)) = (over_edge(q, e, f), seen(q, e, &p.mid, 4)?) else { return Ok(false) };
        // Another wall standing against the step can cut its edges into pieces, not alike above and
        // below: the face between them is square all the same when all of it lies over the edge.
        if let (Some(line), Some(points)) = (straight(q, e, &p.mid)?, edge_points(q, side)) {
            let mut over = true;
            for at in points {
                over = over && on_line(line, ms::onto_plane(&p.mid, at).map_err(ops_err("a face at a step"))?, matching);
            }
            return Ok(over);
        }
        for other in face_edges(q, side).into_iter().filter(|x| over_edge(q, *x, side) == Some(to)) {
            if seen(q, other, &p.mid, 4)?.is_some_and(|there| same_curve(&here, &there, matching)) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut square = !ours.is_empty() && !theirs.is_empty();
    for (edges, f, to) in [(&ours, pf, rf), (&theirs, rf, pf)] {
        for e in edges {
            square = square && faces_it(*e, f, to)?;
        }
    }
    let loose: Vec<usize> = ours
        .iter()
        .filter(|e| !runs.iter().any(|(x, _)| x == *e))
        .chain(theirs.iter().filter(|e| !runs.iter().any(|(_, x)| x == *e)))
        .copied()
        .collect();
    let loose = (!loose.is_empty()).then(|| if loose.iter().all(|e| q.edge_is_line(*e)) { UNMATCHED } else { CURVED });
    let lines = if square { made_one(lines, [&our_loops, &their_loops], matching) } else { lines };
    // A face between them that lies on one level is another thickness of the wall.
    let level = |f: usize| {
        edge_points(q, f).is_some_and(|points| {
            let heights = points.iter().map(|at| distance_along(*at, p.mid.point, p.mid.outward));
            let (lo, hi) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
            hi - lo <= level_slack(matching)
        })
    };
    let ledge = between.iter().any(|f| level(*f));
    Ok(Step { flat, pairs: [i, j], others: [pf, rf], between, straight: lines, edges: [ours, theirs], square, loose, ledge })
}

/// How far apart two levels of a wall must lie to be two, and the two edges of a step that leans:
/// the joints' `matching` is for edges, and on a large part lies past a real difference.
fn level_slack(matching: f64) -> f64 {
    matching * 0.01
}

/// `lines`, the straight runs of a square step, with those either side of a wall that stands
/// against the step made one: both sheets carry on there (`loops`, their outlines), and so does the
/// face between them.
fn made_one(lines: Vec<[[[f64; 3]; 2]; 2]>, loops: [&Vec<Vec<[f64; 3]>>; 2], matching: f64) -> Vec<[[[f64; 3]; 2]; 2]> {
    let one_side = |line: [[f64; 3]; 2], loops: &Vec<Vec<[f64; 3]>>| {
        loops
            .iter()
            .any(|corners| corners.iter().zip(corners.iter().skip(1).chain(corners.first())).any(|(p, q)| spanned_by(line, &[[*p, *q]], matching)))
    };
    let mut out: Vec<[[[f64; 3]; 2]; 2]> = Vec::new();
    for mut line in lines {
        // Each it joins may bring it up to one more.
        while let Some((k, whole)) = out.iter().enumerate().find_map(|(k, [a, b])| {
            let whole = [as_one(*a, line[0], matching)?, as_one(*b, line[1], matching)?];
            (one_side(whole[0], loops[0]) && one_side(whole[1], loops[1])).then_some((k, whole))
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

/// A region boolean at a step, its refusal said of the wall of `faces`.
fn boolean(a: &[Region2], b: &[Region2], op: BoolOp, faces: [usize; 2]) -> Result<Vec<Region2>> {
    planar_regions_boolean(a, b, op, SLACK)
        .map_err(|e| stop_or(e, |e| DocError::Invalid(format!("midsurface: the steps of the wall of faces {faces:?}: {e}"))))
}

/// Whether `regions` are nothing but where two outlines touch, no piece wider than `matching`.
fn only_touch(regions: &[Region2], matching: f64) -> bool {
    undecided_area(regions, matching) <= 0.0
}

/// The pairs `chosen` with every other pair of `analysis` that one of their walls steps to: what a
/// sheet on one level runs through, whatever keeps those pairs from being built on their own.
/// Pairs with a face in `excluded`, and those of the faces of one of `left_out`, are left out. In the
/// analysis's order.
pub fn with_their_steps(body: &Body, analysis: &Analysis, chosen: Vec<Pair>, excluded: &[usize], left_out: &[[usize; 2]]) -> Vec<Pair> {
    let q = Query::of(body);
    let matching = (body.size() * 1e-6).max(1e-6) * 100.0;
    let borders = borders_of(body, &q);
    let on = by_face(&analysis.pairs);
    let mut taken: Vec<bool> = analysis.pairs.iter().map(|p| chosen.iter().any(|c| c.faces == p.faces)).collect();
    let mut open: Vec<usize> = taken.iter().enumerate().filter(|(_, t)| **t).map(|(i, _)| i).collect();
    while let Some(i) = open.pop() {
        let rims = rims_of(&q, &borders, analysis.pairs.iter().zip(&taken).filter(|(_, t)| **t).map(|(p, _)| p), matching);
        let Some(p) = analysis.pairs.get(i).filter(|p| can_step(p)) else { continue };
        for flat in p.faces {
            let more: Vec<(usize, usize)> = on
                .get(&flat)
                .into_iter()
                .flatten()
                .filter(|j| taken.get(**j) == Some(&false))
                .filter_map(|j| analysis.pairs.get(*j).map(|r| (*j, r)))
                .filter(|(_, r)| !r.faces.iter().any(|f| excluded.contains(f)) && !left_out.iter().any(|two| r.is_of(*two)))
                .map(|(j, r)| (j, across(r, flat)))
                .filter(|(_, other)| !rims.contains(other))
                .collect();
            if more.is_empty() {
                continue;
            }
            // The faces of the walls being built stop the way, and so do those looked for.
            let mut held: HashSet<usize> = analysis.pairs.iter().zip(&taken).filter(|(_, taken)| **taken).flat_map(|(p, _)| p.faces).collect();
            held.extend(more.iter().map(|(_, other)| *other));
            let (_, reached) = over_steps(&borders, across(p, flat), flat, &held, &rims);
            for (j, _) in more.iter().filter(|(_, other)| reached.contains(other)) {
                if let Some(t) = taken.get_mut(*j) {
                    *t = true;
                    open.push(*j);
                }
            }
        }
    }
    let mut out: Vec<Pair> = analysis.pairs.iter().zip(&taken).filter(|(_, t)| **t).map(|(p, _)| p.clone()).collect();
    out.extend(chosen.into_iter().filter(|c| !analysis.pairs.iter().any(|p| p.faces == c.faces)));
    out
}

/// The largest thickness to scan for with `opts` when none was asked for and its steps are to be
/// built on: its own (what [`suggested_max_thickness`] gives for the walls alone), or the thickest
/// one that a wall within it steps to, which would else be left out as past the limit.
///
/// # Errors
/// As [`analyze`].
pub fn limit_with_steps(body: &Body, opts: &Options) -> Result<f64> {
    let probe = probe_max_thickness(body);
    if opts.steps == StepMode::Apart || opts.max_thickness >= probe {
        return Ok(opts.max_thickness);
    }
    let analysis = analyze(body, &Options { max_thickness: probe, ..*opts })?;
    let walls = analysis.pairs.iter().filter(|p| p.confidence == Confidence::High && p.thickest <= opts.max_thickness).cloned().collect();
    let all = with_their_steps(body, &analysis, walls, &[], &[]);
    Ok(all.iter().map(|p| p.thickest).fold(opts.max_thickness, f64::max))
}

/// Whether a wall of `pairs` steps from one of them to another.
///
/// # Errors
/// A refusal of the kernel's; work that was stopped.
pub fn any_step(body: &Body, pairs: &[Pair]) -> Result<bool> {
    Ok(!steps_of(body, &Query::of(body), pairs, (body.size() * 1e-6).max(1e-6) * 100.0)?.is_empty())
}

/// `pairs` as a build makes its sheets of them when a step does what `how` says. A level with no
/// step left to place it at (a parameter made the wall one thickness) leaves the wall its own
/// mid-plane, and its sheet says so.
///
/// # Errors
/// A level off the wall, or measured from a flat side the wall does not have; a refusal of the
/// kernel's; work that was stopped.
pub(super) fn settle(body: &Body, pairs: &[Pair], how: StepMode) -> Result<Settled> {
    let matching = (body.size() * 1e-6).max(1e-6) * 100.0;
    let q = Query::of(body);
    let steps = if how == StepMode::Apart { Vec::new() } else { steps_of(body, &q, pairs, matching)? };
    match how {
        StepMode::Level(at) if !steps.is_empty() => Ok(Settled { pairs: one_level(pairs, &steps, at, matching)?, links: Vec::new() }),
        StepMode::Connected if !steps.is_empty() => connected(&q, pairs, steps, matching),
        StepMode::Level(Some(d)) => {
            let mut pairs = pairs.to_vec();
            let on = pairs.iter_mut().find(|p| can_step(p) && d >= 0.0 && d <= p.thickness + level_slack(matching));
            let Some(on) = on else {
                return Err(DocError::Invalid(format!("Midsurface: `level` {d} mm is outside the wall: none of the flat walls built is that thick")));
            };
            on.stepped.note = Some(format!("{NO_STEP} and steps nowhere, so `level` places nothing: the sheet lies halfway through it"));
            Ok(Settled { pairs, links: Vec::new() })
        }
        _ => Ok(Settled { pairs: pairs.to_vec(), links: Vec::new() }),
    }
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
        for [a, b] in &s.straight {
            let mut flat = Vec::new();
            for at in [*a, *b].into_iter().flatten() {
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
            if !only_touch(&boolean(&strip, &one.shared, BoolOp::Cut, base.faces)?, level_slack(matching)) {
                one.shared = boolean(&one.shared, &strip, BoolOp::Union, base.faces)?;
            }
        }
        let fresh: Vec<usize> = s.between.iter().filter(|f| !one.stepped.between.contains(f)).copied().collect();
        one.stepped.between.extend(fresh);
    }
    one.overlap_area = one.shared.iter().map(|r| r.area()).sum();
    let elsewhere: Vec<String> =
        mine.iter().filter(|p| p.faces != base.faces).map(|p| format!("{:.3} mm at faces {:?}", p.thickness, p.faces)).collect();
    let apart =
        if one.shared.len() > base.shared.len() { "; it is in pieces, as a step between them follows a curve or is no straight run" } else { "" };
    one.stepped.note = Some(format!(
        "{ONE_LEVEL} where the wall steps in thickness, and carries {:.3} mm: the wall is {}{apart}",
        one.thickness,
        elsewhere.join(", ")
    ));
    Ok(Some(one))
}

/// `pairs` each covering its own part of its wall once, and how their sheets are connected
/// ([`StepMode::Connected`]).
fn connected(q: &Query, pairs: &[Pair], steps: Vec<Step>, matching: f64) -> Result<Settled> {
    let mut pairs = pairs.to_vec();
    let mut links = Vec::new();
    // What each step runs round, found before any is cut out.
    let mut round: Vec<Option<Opening>> = Vec::new();
    for s in &steps {
        round.push(opening_round(q, &pairs, s, matching)?);
    }
    for o in round.iter().flatten() {
        if let (Some(cut), Some(p)) = (&o.cut, pairs.get_mut(o.wall))
            && !p.stepped.cut.contains(cut)
        {
            cut_out(p, cut, matching)?;
        }
    }
    for (s, round) in steps.into_iter().zip(round) {
        let [i, j] = s.pairs;
        for n in s.pairs {
            if let Some(p) = pairs.get_mut(n) {
                let fresh: Vec<usize> = s.between.iter().filter(|f| !p.stepped.between.contains(f)).copied().collect();
                p.stepped.between.extend(fresh);
            }
        }
        let (Some(p), Some(r)) = (pairs.get(i), pairs.get(j)) else { continue };
        let theirs = regions_in(r, &p.frame)?;
        let link = |by: Between, why| Link { pairs: s.pairs, faces: s.others, by, why };
        if round.as_ref().is_some_and(|o| o.cut.is_none()) {
            links.push(link(Between::Straight(Vec::new()), Some(FOOT)));
        } else if s.ledge {
            links.push(link(Between::Straight(Vec::new()), Some(LEDGE)));
        } else if !only_touch(&boolean(&p.shared, &theirs, BoolOp::Intersect, p.faces)?, matching) {
            links.push(link(Between::Straight(Vec::new()), Some(OVERLAP)));
        } else if let Some(Opening { wall, pad, cut: Some(opening), whole: true }) = round {
            let (Some(under), Some(on)) = (pairs.get(wall), pairs.get(pad)) else { continue };
            let origin = ms::onto_plane(&under.mid, array(under.frame.origin)).map_err(ops_err("a step's level"))?;
            let plane = Plane { origin: vec3(origin), x: under.frame.x, y: under.frame.y };
            links.push(link(Between::Round(plane, opening.outer, height_over(&plane, on.mid.point)), None));
        } else {
            links.push(link(Between::Straight(s.straight), s.loose));
        }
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
    /// Whether the step is square and runs all the way round it.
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
            let cut = if runs_along(q, under, &opening.outer, foot, matching)? {
                Some(opening.clone())
            } else if s.square && covered.len() == 1 && only_touch(&boolean(&covered, one, BoolOp::Cut, under.faces)?, matching) {
                covered.into_iter().next()
            } else {
                None
            };
            let whole = match &cut {
                Some(c) => s.square && runs_along(q, under, &c.outer, top, matching)?,
                None => false,
            };
            return Ok(Some(Opening { wall, pad, cut, whole }));
        }
    }
    Ok(None)
}

/// Whether every side of `outline`, in pair `p`'s frame, lies along the body's `edges`, seen on the
/// pair's mid-plane: a straight side along straight ones that reach both its ends, a curved one by
/// its middle.
fn runs_along(q: &Query, p: &Pair, outline: &Loop2, edges: &[usize], matching: f64) -> Result<bool> {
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
            together(side[0], side[1], matching) || spanned_by(side, &lines, matching)
        } else {
            let middle = on(s.point_at(0.5))?;
            curves.iter().any(|c| on_curve(c, middle, matching))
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

/// The faces between the levels of `links`, as sheets of their own after those `built`: each on
/// the two sheets' edges as the joints left them (`before`: the sheets as they were made). The
/// sheets' sides are cut where such a face ends partway along one, so that the two have an edge in
/// common. A step not connected, or not all along, is said on its first pair's sheet.
///
/// # Errors
/// A refusal of the kernel's to make a face; work that was stopped.
pub(super) fn connect(built: &mut Vec<(usize, Sheet)>, before: &[(usize, Sheet)], links: Vec<Link>, matching: f64) -> Result<()> {
    let mut faces: Vec<(usize, Sheet)> = Vec::new();
    for link in links {
        let [i, j] = link.pairs;
        let live = |n: usize| built.iter().find(|(m, s)| *m == n && !s.collapsed).map(|(_, s)| s);
        let (Some(a), Some(b)) = (live(i), live(j)) else { continue };
        let thickness = 0.5 * (a.thickness + b.thickness);
        let theirs = b.faces;
        let mut why = link.why;
        let mut made: Vec<(Vec<[f64; 3]>, Body)> = Vec::new();
        let what = |e: KernelError| stop_or(e, |e| DocError::Invalid(format!("midsurface: the step between faces {:?}: {e}", link.faces)));
        match &link.by {
            Between::Round(plane, outline, height) => {
                made.push((Vec::new(), extrude_sheet(plane, std::slice::from_ref(&outline.segs), 0.0, *height).map_err(what)?));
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
                for [on_a, on_b] in runs {
                    let (Some(p), Some(r)) = (now(i, *on_a), now(j, *on_b)) else {
                        why = why.or(Some(SHORT));
                        continue;
                    };
                    let Some((plane, corners)) = face_between(p, r, level_slack(matching)) else {
                        why = why.or(Some(SHORT));
                        continue;
                    };
                    let outline = distinct_corners(&frame_of(&plane), &corners)?;
                    let region = Region2 { outer: Loop2::polygon(&outline), holes: Vec::new() };
                    made.push((corners.to_vec(), patch_region(&plane, &region).map_err(what)?));
                }
            }
        }
        for (corners, body) in made {
            for (_, sheet) in built.iter_mut().filter(|(m, s)| (*m == i || *m == j) && !s.curved && !s.collapsed) {
                sheet.corners = cut_at(&sheet.corners, &corners, matching);
            }
            faces.push((
                i,
                Sheet {
                    body: Some(body),
                    faces: link.faces,
                    thickness,
                    corners,
                    outline: Loop2::default(),
                    curved: true,
                    collapsed: false,
                    normal: [0.0; 3],
                    frame: Plane::XY,
                    holes: Vec::new(),
                    notes: Vec::new(),
                    stepped: Stepped::default(),
                },
            ));
        }
        if let Some(why) = why
            && let Some((_, sheet)) = built.iter_mut().find(|(m, s)| *m == i && !s.collapsed)
        {
            say(sheet, format!("a joint with the sheet of faces {theirs:?} was not made all along the step between them: {why}"));
        }
    }
    built.extend(faces);
    Ok(())
}
