//! A weld made at a bearer that was joined into another part since ([`super::own_run`], W948): joining adds no weld. So its From/To,
//! its lengths, its ring all around and its tacks are laid as on that bearer alone: on the standing part as it is up to the next
//! bearer, and none of it over that one. So is a butt or an edge weld on the plate that runs on past its own ([`seams`]), a weld on
//! several joints, and one clicked at bearers with others between them, which is laid at each by itself ([`at_own_bearers`], W948e),
//! its tacks numbered on from one to the next ([`at_this_one`], W948f).

use std::cell::RefCell;
use std::collections::BTreeSet;

use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, affine};

use super::{Named, Path, clicked_at, in_feet, joined_since, on_whole_joint, round, since, standing, stretches};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::{
    BuiltWeld, Result, TOUCH, WeldNotice, arr, beside, cross, distance_within, fillet_joints, joint_faces, joints_between, left_out, lengths,
    openings, path_closes, picked, run_length, to_segment, vadd, vscale, vsub, vunit, walls,
};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, find_joints};

/// How many parts cut short are kept ([`up_to`]).
const CUT_KEPT: usize = 16;

/// The groups of picks that name a weld's joints and its places.
const PLACED: [&str; 4] = ["line", "groove", "area", "point"];

/// A joint of a weld on bearers: the part that runs on over them, its normal there and theirs, the joint's stretches in order, and
/// the runs of those that are the weld's own, each by its first and last.
struct OnBearers {
    wall: usize,
    /// The part's face there and the bearers' part, of a joint a fillet is laid in.
    face: Option<usize>,
    floor: Option<usize>,
    sides: [[f64; 3]; 2],
    foot: Vec<Path>,
    own: Vec<[usize; 2]>,
}

impl OnBearers {
    /// The joint, `others` of its stretches on what was joined to the weld's own bearers since.
    fn new(wall: usize, on: Option<[usize; 2]>, sides: [[f64; 3]; 2], foot: Vec<Path>, others: &BTreeSet<usize>) -> Self {
        let mut own: Vec<[usize; 2]> = Vec::new();
        for k in (0..foot.len()).filter(|k| !others.contains(k)) {
            match own.last_mut() {
                Some(run) if run[1] + 1 == k => run[1] = k,
                _ => own.push([k, k]),
            }
        }
        OnBearers { wall, face: on.map(|[face, _]| face), floor: on.map(|[_, floor]| floor), sides, foot, own }
    }

    /// The stretches beside the run `run`.
    fn past(&self, [from, to]: [usize; 2]) -> impl Iterator<Item = Path> {
        self.foot.iter().enumerate().filter(move |(k, _)| !(from..=to).contains(k)).map(|(_, &path)| path)
    }

    /// Where the part ends on the openings from the ends of the run `run` to the next bearers.
    fn stops(&self, [from, to]: [usize; 2], parts: &[(&str, &Body)]) -> Vec<Stop> {
        let before = (from > 0).then(|| [self.foot[from][0], self.foot[from - 1][1]]);
        let after = (to + 1 < self.foot.len()).then(|| [self.foot[to][1], self.foot[to + 1][0]]);
        let floor = self.floor.map(|part| parts[part].1);
        [before, after].into_iter().flatten().map(|opening| Stop::before(opening, floor, self.sides[1])).collect()
    }

    /// The run `run` from end to end.
    fn span(&self, [from, to]: [usize; 2]) -> Path {
        [self.foot[from][0], self.foot[to][1]]
    }
}

/// The group of picks that the clicks of `s` along its joints are in.
fn clicks_of(s: &WeldSettings) -> &'static str {
    if s.weld_type == "butt" { "groove" } else { "line" }
}

/// The joints of the weld `s` on bearers of which one was joined to others since it was made; `None` for any other.
fn on_bearers(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<OnBearers>> {
    let by_places = s.weld_type != "tack" && s.picks.get("point").is_some_and(|points| !points.is_empty());
    let kind = matches!(s.weld_type.as_str(), "fillet" | "tack" | "butt" | "edge");
    let clicks = s.picks.get(clicks_of(s))?;
    if !kind || s.path.is_some() || s.stretch.is_some() || s.contact.is_some() || by_places {
        return None;
    }
    // (only a click that knows how long its joint was can tell)
    if clicks.iter().all(|p| p.from_edges.as_ref().is_none_or(|from| from.long.is_none())) {
        return None;
    }
    let joints = match s.weld_type.as_str() {
        "fillet" => on_floors(s, parts),
        "tack" => on_floors(s, parts).or_else(|| on_plates(s, parts)),
        _ => on_plates(s, parts),
    }?;
    joints.iter().any(|on| on.own.iter().any(|&run| on.past(run).next().is_some())).then_some(joints)
}

/// The joints of the fillet or tack weld `s` on floors; `None` where one is within a part, or round, or not read as one line of feet.
fn on_floors(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<OnBearers>> {
    let line = picked(s, "line", parts).ok()?;
    let mut read: Vec<(Named, Vec<Path>, Vec<[f64; 3]>)> = Vec::new();
    for pick in fillet_joints(&line, parts).0 {
        let named = joint_faces(&pick, parts)?;
        let pair = named.1.map(|(part, ..)| part);
        if pair[0] == pair[1] || round::feet(&named, parts).is_some() {
            return None;
        }
        let at = clicked_at(s, &line, &pick, &named, parts);
        let far = |j: &FoundJoint| at.iter().map(|&q| to_segment(q, j.path)).fold(f64::INFINITY, f64::min);
        let one = stretches(&named, parts).into_iter().min_by(|x, y| far(x).total_cmp(&far(y)))?;
        // (the tops of the bearers may be one face or a face each)
        let wall = standing(&named, parts)[0];
        let on_wall = |j: &FoundJoint| {
            j.kind == JointKind::InsideCorner && j.arc.is_none() && j.faces.iter().any(|f| f.part == wall && f.face == named.1[wall].1)
        };
        let mut found = find_joints(pair.map(|part| parts[part].1), DEFAULT_REACH_MM).ok()?;
        found.retain(on_wall);
        let lines = in_feet(&named, &openings::runs(&openings::in_line(&found, &one)), parts);
        // (openings in the wall part feet, each with a click of its own)
        let [feet] = &lines[..] else { return None };
        let [foot] = &feet[..] else { return None };
        // (two bearers clicked, a top each: one line)
        let own = |named: &Named| standing(named, parts).map(|k| named.1[k])[0];
        let mine = (own(&named).0, own(&named).1);
        let same = |(other, line, _): &&mut (Named, Vec<Path>, Vec<[f64; 3]>)| {
            let ends = line.first().zip(line.last()).map(|(a, b)| [a[0], b[1]]);
            (own(other).0, own(other).1) == mine && ends.is_some_and(|ends| to_segment(openings::between(one.path, 0.5), ends) <= TOUCH)
        };
        match read.iter_mut().find(same) {
            Some((.., clicks)) => clicks.extend(at),
            None => read.push((named, foot.clone(), at)),
        }
    }
    let on = |(named, foot, at): (Named, Vec<Path>, Vec<[f64; 3]>)| {
        let others = joined_since(s, &named, &foot, &at, parts);
        let sides = standing(&named, parts).map(|k| named.1[k]);
        OnBearers::new(sides[0].0, Some([sides[0].1, sides[1].0]), sides.map(|(.., normal)| normal), foot, &others)
    };
    (!read.is_empty()).then(|| read.into_iter().map(on).collect())
}

/// A straight joint of a butt or edge weld, or of tacks where no fillet goes: its two parts, the way out of it, and all the
/// stretches in line with it between them, in order.
struct Seam {
    pair: [usize; 2],
    air: [f64; 3],
    foot: Vec<Path>,
}

/// The straight joints that the picks of `s` name beside plates ([`Seam`]); none where they name none, or a curved one.
fn seams(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Seam> {
    let kind = (s.weld_type == "edge").then_some(JointKind::Flush);
    let Ok((pair, joints, order)) = joints_between(s, parts, kind, "no joint") else { return Vec::new() };
    if joints.iter().any(|j| j.arc.is_some()) {
        return Vec::new();
    }
    let reach = joints.iter().flat_map(|j| j.gap).fold(DEFAULT_REACH_MM, f64::max);
    let Ok(all) = find_joints(pair, reach) else { return Vec::new() };
    let read = |one: &FoundJoint| {
        // (as far as the ways out of the two look alike)
        let alike = |j: &&FoundJoint| {
            j.kind == one.kind && j.arc.is_none() && affine::distance_along([0.0; 3], one.air, j.air) > beside::SAME_WAY
        };
        let found: Vec<FoundJoint> = all.iter().filter(alike).cloned().collect();
        let foot = openings::lines(&openings::runs(&openings::in_line(&found, one))).into_iter().next()?;
        Some(Seam { pair: order, air: one.air, foot })
    };
    joints.iter().filter_map(read).collect()
}

/// How far `q` is from the nearest of the stretches `foot`.
fn off(q: [f64; 3], foot: &[Path]) -> f64 {
    foot.iter().map(|&path| to_segment(q, path)).fold(f64::INFINITY, f64::min)
}

/// How long the joint is that each of the clicks of the butt weld, the edge weld or the tacks `s` is made at, from end to end over its
/// openings ([`super::clicked_lengths`]).
pub(super) fn seam_lengths(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Option<f64>> {
    let seams = seams(s, parts);
    let long = |p: &WeldPick| {
        let q = p.edge.or(p.face)?;
        let foot = &seams.iter().min_by(|x, y| off(q, &x.foot).total_cmp(&off(q, &y.foot)))?.foot;
        Some(run_length([foot.first()?[0], foot.last()?[1]]))
    };
    s.picks.get(clicks_of(s)).map_or(&[][..], Vec::as_slice).iter().map(long).collect()
}

/// The joints of the weld `s` between plates ([`seams`]); `None` where it is not one of the two plates alone that runs on over the
/// openings of one of them.
fn on_plates(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<OnBearers>> {
    let picks = s.picks.get(clicks_of(s))?;
    let seams = seams(s, parts);
    let clicks: Vec<[f64; 3]> = picks.iter().filter_map(|p| p.edge.or(p.face)).collect();
    let read = |(k, seam): (usize, &Seam)| -> Option<OnBearers> {
        let Seam { pair, air, foot } = seam;
        // the plate that lies along every opening, the other one away from it
        let mut wall = None;
        for two in foot.windows(2) {
            let opening = [two[0][1], two[1][0]];
            let (at, reach) = (openings::between(opening, 0.5), DEFAULT_REACH_MM + run_length(opening));
            let far = pair.map(|part| distance_within(parts[part].1, at, reach));
            let goes_on = usize::from(far[1] < far[0]);
            let told = far[goes_on] <= reach && far[1 - goes_on] > far[goes_on] + TOUCH;
            if !told || wall.is_some_and(|part| part != pair[goes_on]) {
                return None;
            }
            wall = Some(pair[goes_on]);
        }
        let wall = wall.unwrap_or(pair[0]);
        let mine = |q: &[f64; 3]| (0..seams.len()).min_by(|&x, &y| off(*q, &seams[x].foot).total_cmp(&off(*q, &seams[y].foot))) == Some(k);
        let at: Vec<[f64; 3]> = clicks.iter().copied().filter(mine).collect();
        let nothing = |opening: Path| {
            let at = openings::between(opening, 0.5);
            parts.iter().enumerate().all(|(part, (_, body))| part == wall || distance_within(body, at, 2.0 * TOUCH) > TOUCH)
        };
        let others = since(picks, foot, &at, parts, &nothing);
        let [from, to] = *foot.first()?;
        let along = vscale(vsub(to, from), 1.0 / run_length([from, to]));
        Some(OnBearers::new(wall, None, [*air, cross(*air, along)], foot.clone(), &others))
    };
    let all = seams.iter().enumerate().map(read).collect::<Option<Vec<OnBearers>>>()?;
    (!all.is_empty()).then_some(all)
}

/// The stretches of the joints of `s` that lie on bearers joined to its own since: it is laid on none of them.
pub(super) fn on_others(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Path> {
    let on = on_bearers(s, parts).unwrap_or_default();
    let bare = |on: &OnBearers| {
        let own = |k: &usize| on.own.iter().any(|&[from, to]| (from..=to).contains(k));
        (0..on.foot.len()).filter(|k| !own(k)).map(|k| on.foot[k]).collect::<Vec<Path>>()
    };
    on.iter().flat_map(bare).collect()
}

/// Where the standing part ends before the next bearer: a place on the opening to that, and the unit direction on from there square to
/// the plane it ends in, along that bearer's edge.
#[derive(Clone, Copy, PartialEq)]
struct Stop {
    at: [f64; 3],
    on: [f64; 3],
}

impl Stop {
    /// The least part of the way along the bar that an edge's normal goes: one along the bar parts no two bearers.
    const ACROSS: f64 = 0.2;

    /// The stop on `opening`, from its own bearer's end to the next one, of the part `floor` with the normal `up`.
    fn before(opening: Path, floor: Option<&Body>, up: [f64; 3]) -> Self {
        let [from, to] = opening;
        let way = vscale(vsub(to, from), 1.0 / run_length(opening));
        let lean = |on: [f64; 3]| affine::distance_along([0.0; 3], on, way);
        // (the bearer may lie at a slant under the bar: square to the bar no plane parts two that are nearer than it is wide)
        let square = floor.and_then(|floor| {
            let edges = floor.edge_faces_and_points();
            let normal = |(e, (_, points)): (usize, &(Vec<u32>, Vec<solidcraft_kernel::api::Vec3>))| {
                let ends = [arr(*points.first()?), arr(*points.last()?)];
                if to_segment(to, ends) > TOUCH || !matches!(floor.edge_curve_kind(e), EdgeCurveKind::Line) {
                    return None;
                }
                let along = vunit(vsub(ends[1], ends[0]))?;
                (affine::distance_along([0.0; 3], up, along).abs() < 1e-6).then(|| cross(up, along))
            };
            edges.iter().enumerate().filter_map(normal).max_by(|x, y| lean(*x).abs().total_cmp(&lean(*y).abs()))
        });
        let square = square.filter(|on| lean(*on).abs() >= Self::ACROSS).and_then(vunit);
        let on = square.map_or(way, |on| vscale(on, lean(on).signum()));
        // (out of the reach joints are looked for in, and never nearer to the weld than halfway)
        let short = 2.0 * DEFAULT_REACH_MM / (lean(on) * run_length(opening));
        Stop { at: openings::between(opening, 1.0 - short.min(0.5)), on }
    }

    /// How far `q` lies past it.
    fn past(&self, q: [f64; 3]) -> f64 {
        affine::distance_along(self.at, self.on, q)
    }
}

/// `wall` as far as `stop`, shortly before the next bearer; `up`: the floor's normal. The last ones are kept: one build asks several
/// times, and an open editor knows its parts by the bodies.
fn up_to(wall: &Body, stop: Stop, up: [f64; 3]) -> Option<Body> {
    type Cut = (Body, Stop, Body);
    thread_local!(static MADE: RefCell<Vec<Cut>> = const { RefCell::new(Vec::new()) });
    if let Some(cut) = MADE.with_borrow(|made| made.iter().find(|(of, at, _)| of.same(wall) && *at == stop).map(|(_, _, cut)| cut.clone())) {
        return Some(cut);
    }
    let _span = solidcraft_profile::span("weld", "wall_up_to_the_next_bearer");
    let bounds = wall.exact_bounds().ok()?;
    let all = run_length([arr(bounds.min), arr(bounds.max)]);
    let across = cross(up, stop.on);
    // (wide enough for a wall that leans as well)
    let corner = |[x, y]: [f64; 2]| vadd(stop.at, vadd(vscale(across, x * 4.0 * all), vscale(up, y * 4.0 * all)));
    let outline = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(corner);
    let past = walls::prism(&outline, stop.on, 2.0 * all)?;
    let cut = solidcraft_kernel::boolean(wall, &past, BoolOp::Cut).ok().flatten()?;
    MADE.with_borrow_mut(|made| {
        made.truncate(CUT_KEPT - 1);
        made.insert(0, (wall.clone(), stop, cut.clone()));
    });
    Some(cut)
}

/// The runs of a weld at one bearer: the part that runs on over it and where that is cut short, the floor's normal, and each run by the
/// place of its joint and by its first and last stretch.
struct Bearer {
    wall: usize,
    up: [f64; 3],
    stops: Vec<Stop>,
    runs: Vec<(usize, [usize; 2])>,
}

impl Bearer {
    /// Whether the run `run` of `on` lies on this bearer: whole on the part cut short, and all beside it cut away.
    fn holds(&self, on: &OnBearers, run: [usize; 2]) -> bool {
        let cut_away = |path: Path| self.stops.iter().any(|stop| path.iter().all(|&q| stop.past(q) >= -TOUCH));
        on.wall == self.wall
            && on.span(run).iter().all(|&q| self.stops.iter().all(|stop| stop.past(q) <= TOUCH))
            && on.past(run).all(cut_away)
    }
}

/// The runs of the joints `on` by the bearer they lie on: both sides of a bar are welded there as one, its ring all around too.
fn by_bearer(on: &[OnBearers], parts: &[(&str, &Body)]) -> Vec<Bearer> {
    let of = |(j, on): (usize, &OnBearers)| on.own.iter().map(|&run| (j, run, on.stops(run, parts))).collect::<Vec<_>>();
    let mut runs: Vec<(usize, [usize; 2], Vec<Stop>)> = on.iter().enumerate().flat_map(of).collect();
    // (those with others beside them first: they say where the part ends)
    runs.sort_by_key(|(.., stops)| std::cmp::Reverse(stops.len()));
    let mut out: Vec<Bearer> = Vec::new();
    for (j, run, stops) in runs {
        match out.iter_mut().find(|bearer| bearer.holds(&on[j], run)) {
            Some(bearer) => bearer.runs.push((j, run)),
            None => out.push(Bearer { wall: on[j].wall, up: on[j].sides[1], stops, runs: vec![(j, run)] }),
        }
    }
    out
}

/// Which bearer of `all`, joint of `on` and run of that the pick `p` is nearest; `None` for one at no place.
fn nearest(p: &WeldPick, on: &[OnBearers], all: &[Bearer]) -> Option<(usize, usize, [usize; 2])> {
    let q = p.point.or(p.edge).or(p.face)?;
    let runs = all.iter().enumerate().flat_map(|(g, at)| at.runs.iter().map(move |&(j, run)| (g, j, run)));
    let far = |&(_, j, run): &(usize, usize, [usize; 2])| to_segment(q, on[j].span(run));
    runs.min_by(|x, y| far(x).total_cmp(&far(y)))
}

/// The bearers `all` in the order the tacks `s` were laid at them before they were joined: as clicked, by the clicks on the bearers
/// themselves where there are any.
fn as_clicked(s: &WeldSettings, parts: &[(&str, &Body)], on: &[OnBearers], all: Vec<Bearer>) -> Vec<Bearer> {
    let clicks = s.picks.get(clicks_of(s)).map_or(&[][..], Vec::as_slice);
    let first = |g: usize, walls_too: bool| {
        let its = |p: &WeldPick| {
            nearest(p, on, &all).is_some_and(|(at, j, _)| at == g && (walls_too || p.body.as_deref() != Some(parts[on[j].wall].0)))
        };
        clicks.iter().position(its).unwrap_or(usize::MAX)
    };
    let places: Vec<[usize; 2]> = (0..all.len()).map(|g| [first(g, false), first(g, true)]).collect();
    let mut placed: Vec<([usize; 2], Bearer)> = places.into_iter().zip(all).collect();
    placed.sort_by_key(|(place, _)| *place);
    placed.into_iter().map(|(_, bearer)| bearer).collect()
}

/// A weld at one of its own bearers, with the standing part ending before the next one.
pub(in crate::weld_build) struct AtBearer {
    /// The weld, its picks on that part.
    pub(in crate::weld_build) asked: WeldSettings,
    part: usize,
    wall: Body,
}

impl AtBearer {
    /// `parts`, as they were asked about, with that part.
    pub(in crate::weld_build) fn parts<'a>(&'a self, parts: &[(&'a str, &'a Body)]) -> Vec<(&'a str, &'a Body)> {
        parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == self.part { &self.wall } else { body })).collect()
    }

    /// A pick on one of [`AtBearer::parts`], back on `parts`.
    pub(in crate::weld_build) fn back(&self, pick: WeldPick, parts: &[(&str, &Body)]) -> WeldPick {
        beside::back(pick, parts, &[self.part])
    }
}

/// The picks of `s` at the bearer `g` of `all`, the runs of the joints `on`: each click goes to the run nearest it. `None` for tacks at
/// places of which none is there.
fn picks_at(s: &WeldSettings, parts: &[(&str, &Body)], on: &[OnBearers], all: &[Bearer], g: usize) -> Option<WeldSettings> {
    if all.len() == 1 {
        return Some(s.clone());
    }
    let nearest = |p: &WeldPick| nearest(p, on, all);
    let mut own = s.clone();
    for (_, picks) in own.picks.iter_mut().filter(|(kind, _)| PLACED.contains(&kind.as_str())) {
        picks.retain(|p| nearest(p).is_none_or(|(at, ..)| at == g));
    }
    let places = |s: &WeldSettings| s.picks.get("point").is_some_and(|points| !points.is_empty());
    if places(s) && !places(&own) {
        return None;
    }
    // (the wall clicked once for two bearers whose tops are picked: on it here too)
    let line = s.picks.get("line").map_or(&[][..], Vec::as_slice);
    for &(j, run) in &all[g].runs {
        let (wall, Some(face)) = (on[j].wall, on[j].face) else { continue };
        let on_wall = |p: &WeldPick| p.body.as_deref() == Some(parts[wall].0);
        let there = |p: &WeldPick| on_wall(p) && nearest(p).is_some_and(|(_, joint, _)| joint == j);
        if own.picks.get("line").is_some_and(|line| line.iter().any(there)) {
            continue;
        }
        if let Some(clicked) = line.iter().find(|p| on_wall(p) && p.face.is_some() && p.index == Some(face)) {
            let at = vadd(openings::between(on[j].span(run), 0.5), vscale(on[j].sides[1], 2.0 * TOUCH));
            own.picks.entry("line".to_owned()).or_default().push(WeldPick { face: Some(at), name: None, from_edges: None, ..clicked.clone() });
        }
    }
    Some(own)
}

/// The weld `s` at each bearer it was made at, where one of those is joined into a part with others under the same joint; `None` for any
/// other, and where the standing part does not end between them (it is laid as on one floor there).
pub(in crate::weld_build) fn at_own_bearers(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<AtBearer>> {
    let on = on_bearers(s, parts)?;
    let mut all = by_bearer(&on, parts);
    // (a plain fillet at several is taken off the others by [`super::only_clicked`])
    if all.len() > 1 && !on_whole_joint(s) {
        return None;
    }
    if s.weld_type == "tack" {
        all = as_clicked(s, parts, &on, all);
    }
    let mut out = Vec::with_capacity(all.len());
    for (g, at) in all.iter().enumerate() {
        let Some(own) = picks_at(s, parts, &on, &all, g) else { continue };
        let mut wall = parts[at.wall].1.clone();
        for &stop in &at.stops {
            wall = up_to(&wall, stop, at.up)?;
        }
        let from = [parts[at.wall]];
        // (the start saved is an end of one of them)
        let asked = beside::onto(&own, &from, &wall).or_else(|| {
            let mut free = own.clone();
            free.picks.remove("start").and_then(|_| beside::onto(&free, &from, &wall))
        })?;
        out.push(AtBearer { asked, part: at.wall, wall });
    }
    (!out.is_empty()).then_some(out)
}
/// How many tacks what is told of a tack weld places, the ones left out too.
pub(in crate::weld_build) fn tacks_placed(told: &[WeldNotice]) -> usize {
    told.iter().map(|n| if let WeldNotice::Sections { sections, .. } = n { sections.len() } else { 0 }).sum()
}

/// Of the tacks that `told` places, on the arrow side and on the other, how many were asked for and how many are there.
fn tacks_laid(both_sides: bool, told: &[WeldNotice]) -> [[usize; 2]; 2] {
    let missing = told.iter().find_map(|n| if let WeldNotice::TacksLaid { asked, there } = n { Some([*asked, *there]) } else { None });
    // (told where some are missing only: else all are there, as many on each side)
    let (count, other) = (tacks_placed(told), if both_sides { tacks_placed(told) / 2 } else { 0 });
    missing.unwrap_or([[count - other, other]; 2])
}

/// The weld `asked` at one of its bearers as `build` makes it, `before` tacks of it at the others so far: those left out are numbered on
/// over all of them. Where every tack of this one is left out it has no body, and tells where they are, to be ticked on again.
pub(in crate::weld_build) fn at_this_one(
    asked: &WeldSettings,
    before: usize,
    build: impl Fn(&WeldSettings) -> Result<(BuiltWeld, Option<WeldPick>)>,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    if asked.weld_type != "tack" || left_out(asked).is_empty() {
        return build(asked);
    }
    let before = u32::try_from(before).unwrap_or(u32::MAX);
    let mut own = asked.clone();
    own.sections.retain(|section| section.number > before);
    for section in &mut own.sections {
        section.number -= before;
    }
    let made = build(&own);
    let skipped = left_out(&own);
    if made.is_ok() || skipped.is_empty() {
        return made;
    }
    let mut whole = own.clone();
    whole.sections.clear();
    let Ok((mut built, start)) = build(&whole) else { return made };
    if (1..).take(tacks_placed(&built.notices)).any(|number| !skipped.contains(&number)) {
        return made;
    }
    let [asked, _] = tacks_laid(own.both_sides, &built.notices);
    built.bodies.clear();
    built.notices.retain(|n| !matches!(n, WeldNotice::Tack(_) | WeldNotice::TacksLaid { .. }));
    for notice in &mut built.notices {
        if let WeldNotice::Sections { sections, .. } = notice {
            sections.iter_mut().for_each(|section| section.skip = true);
        }
    }
    built.notices.push(WeldNotice::TacksLaid { asked, there: [0, 0] });
    Ok((built, start))
}

/// The welds `each` of the weld `s` at its bearers told as one: how long its paths are as of joints apart, and what is laid of them
/// together, its tacks numbered on from one bearer to the next.
pub(in crate::weld_build) fn as_one_weld(mut each: Vec<BuiltWeld>, s: &WeldSettings) -> BuiltWeld {
    if each.len() == 1
        && let Some(only) = each.pop()
    {
        return only;
    }
    let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    // (of each side of the weld its paths, and whether the longest runs closed)
    let mut sides: Vec<Vec<(f64, bool)>> = Vec::new();
    let (tacks, mut before) = (s.weld_type == "tack", 0);
    let mut laid = [[0; 2]; 2];
    for built in each {
        let closed = path_closes(&built.notices);
        let placed = if tacks { tacks_placed(&built.notices) } else { 0 };
        for (all, own) in laid.iter_mut().zip(tacks_laid(s.both_sides, &built.notices)) {
            *all = [all[0] + own[0], all[1] + own[1]];
        }
        all.bodies.extend(built.bodies);
        let mut side = 0;
        for notice in built.notices {
            match notice {
                WeldNotice::PathLength { length } => {
                    if sides.len() == side {
                        sides.push(Vec::new());
                    }
                    sides[side].push((length, closed));
                    side += 1;
                }
                // (in place of their sum, told just before)
                WeldNotice::JointPaths { lengths, closed } => {
                    if let Some(paths) = side.checked_sub(1).and_then(|side| sides.get_mut(side)) {
                        paths.pop();
                        paths.extend(lengths.into_iter().map(|length| (length, closed)));
                    }
                }
                WeldNotice::BeadsLaid { beads, length } => {
                    let known = all.notices.iter_mut().find_map(|n| match n {
                        WeldNotice::BeadsLaid { beads, length } => Some((beads, length)),
                        _ => None,
                    });
                    match known {
                        Some((count, long)) => (*count, *long) = (*count + beads, *long + length),
                        None => all.notices.push(WeldNotice::BeadsLaid { beads, length }),
                    }
                }
                WeldNotice::Tack(notice) => all.notices.push(WeldNotice::Tack(notice.counted_on(before))),
                // (all together, below)
                WeldNotice::TacksLaid { .. } if tacks => {}
                WeldNotice::Sections { run, mut sections } if tacks => {
                    let on = u32::try_from(before).unwrap_or(u32::MAX);
                    sections.iter_mut().for_each(|section| section.number = section.number.saturating_add(on));
                    let known = all.notices.iter_mut().find_map(|n| match n {
                        WeldNotice::Sections { run, sections } => Some((run, sections)),
                        _ => None,
                    });
                    match known {
                        Some((all_run, all_sections)) => {
                            all_run[1] = run[1];
                            all_sections.append(&mut sections);
                        }
                        None => all.notices.push(WeldNotice::Sections { run, sections }),
                    }
                }
                // (what is laid of a joint is added up, alike or not)
                told if lengths::stopped_at(&told).is_some() || !all.notices.contains(&told) => all.notices.push(told),
                _ => {}
            }
        }
        before += placed;
    }
    let [asked, there] = laid;
    if tacks && asked != there {
        all.notices.push(WeldNotice::TacksLaid { asked, there });
    }
    for paths in sides {
        let Some(&(_, closed)) = paths.iter().max_by(|x, y| x.0.total_cmp(&y.0)) else { continue };
        let lengths: Vec<f64> = paths.iter().map(|path| path.0).collect();
        all.notices.push(WeldNotice::PathLength { length: lengths.iter().sum() });
        if lengths.len() > 1 {
            all.notices.push(WeldNotice::JointPaths { lengths, closed });
        }
    }
    all
}
