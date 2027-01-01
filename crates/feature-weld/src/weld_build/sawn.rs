//! A fillet round the end of a round bar or tube sawn off square and set against the side of a round one
//! (#24180 B30-3, a guard's rail on its post). They touch along one line only, and the gap between them
//! grows round the bar to its sides. The curved bead builder wants a bar coped to the round one it stands
//! on, so for it alone the bar is carried on into that one and cut off at its skin; the parts are only
//! read and nothing moves. The bead lies as round the coped bar, the root under it left open, and past
//! the standard's silent band both legs grow by the widest gap, the user told, as between flat faces
//! ([`crate::weld_fillet_apart`]). Where the gap at the bar's sides passes the standard's limit the bead
//! stops, as round a foot that stands partly off ([`super::partly_off`]): the bar is carried on that far only.
//!
//! So it does beside a bar wider than the round one, which gapes past any limit where it stands out.
//!
//! Not here: a flat bar or a box section, an end that touches at one point only, a round one that is no cylinder.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface};

use super::crossing::{Bar, off_skin};
use super::one_by_one::paths_told;
use super::{
    Asking, BuiltWeld, GAP_SLACK, NO_INSIDE, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, beads_added, boxes_beyond, carried, cross,
    dot, fillet_leg, gapped, in_plain_words, lengths, named, on_face, partly_off, picked_as_saved, plate_thickness, row_of, run_length, vadd, vscale,
    vsub, walked_apart,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet_apart::FilletRefusal;
use crate::weld_joints::{DEFAULT_REACH_MM, GapLimit, max_gap};
use crate::weld_plug::inner_point;

type P3 = [f64; 3];

/// How far past the widest gap the bar is carried into the other before it is cut off there (mm).
const PAST: f64 = 1.0;

/// Two directions along one line (or, near 0, square to each other).
const IN_LINE: f64 = 1e-6;

/// The bar cannot be carried on to the round one.
const NOT_CLOSED: WeldBuildRefusal =
    WeldBuildRefusal::NotBuiltYet("a fillet round this bar's sawn end: cope the bar to the round one, or cut its end square and clean");

/// Where the bead stops, its lengths are cut from it whole ([`lengths::build`]); told only where that fails.
const IN_LENGTHS: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet(
    "lengths, or a start and an end, on a fillet round a bar's sawn end that stops at the bar's sides: weld it along its whole length",
);

/// A bar's sawn end standing against a round part.
pub(super) struct Sawn {
    /// The bar and the part it stands against.
    parts: [usize; 2],
    /// A point in the plane of the bar's flat end, and the way out of it.
    foot: P3,
    n: P3,
    /// A point inside that end; without one the bar cannot be carried on, and the user is told ([`NOT_CLOSED`]).
    inside: Option<P3>,
    /// The bar's skin the bead runs round, and a tube's other one.
    wall: Bar,
    behind: Option<Bar>,
    /// The round part's skin.
    on: Bar,
    /// The gap between the two where it is least and most.
    gap: [f64; 2],
    /// From where to where the bar's end reaches along the round part's axis.
    along: [f64; 2],
    /// Whether the bar's rim stands out past the round part's sides.
    wide: bool,
}

/// The round skin of face `face`.
pub(super) fn skin(body: &Body, face: usize) -> Option<Bar> {
    match face_surface(body, face)? {
        FaceSurface::Cylinder { origin, axis, radius } => Some((arr(origin), arr(axis.vec()), radius)),
        _ => None,
    }
}

/// Whether two skins lie about one axis.
pub(super) fn same_axis(a: &Bar, b: &Bar) -> bool {
    dot(a.1, b.1).abs() > 1.0 - IN_LINE && off_skin(&(a.0, a.1, 0.0), b.0) <= TOUCH
}

/// Whether part `other` stands at an end of `bar` (`edges`: its edges), whose side `side` is face `face`, or
/// against that side; not one that only runs near it, as a second rail on the same post does.
/// shortcut: a flat face against a side more than about 20 mm in diameter may read as apart ([`walked_apart`]
/// closes in slowly there); measure body to body if a bead is ever laid at that bar's end instead.
fn meets(bar: &Body, edges: &[(Vec<u32>, Vec<Vec3>)], face: usize, side: &Bar, other: &Body) -> bool {
    let at_end = |f: usize| -> Option<bool> {
        if f == face || skin(bar, f).is_some_and(|on| same_axis(&on, side)) {
            return None;
        }
        // (not known: with that part, not the bar's other end without a word)
        let Some(q) = inner_point(bar, f) else { return Some(true) };
        let out = arr(bar.face_normal_at(f, q.into()).ok().flatten()?);
        let hits = other.face_hits_by_ray(vsub(q, vscale(out, TOUCH)), out).ok()?;
        Some(hits.first()?.distance <= DEFAULT_REACH_MM + TOUCH)
    };
    let mut beside = edges.iter().filter(|(fs, _)| fs.contains(&(face as u32))).flat_map(|(fs, _)| fs);
    beside.any(|&f| at_end(f as usize) == Some(true)) || walked_apart([other, bar], TOUCH) <= TOUCH
}

/// The sawn ends the picks name, each by its edge, its flat face or the bar's side (the end nearer the
/// click), and which of the picks name one or the round part under one.
pub(super) fn found(line: &[Picked], parts: &[(&str, &Body)]) -> (Vec<Sawn>, Vec<bool>) {
    let names = named(&[line]);
    let mut all: Vec<Sawn> = Vec::new();
    let mut used = vec![false; line.len()];
    for (k, p) in line.iter().enumerate() {
        let body = parts[p.part].1;
        let edges = body.edge_faces_and_points();
        // a side picked with a part at an end of the bar, or against its side, names the joint with that one,
        // not the bar's other end
        let side = if p.edge { None } else { skin(body, p.index) };
        let with_another = side.is_some_and(|side| {
            let near = |b: usize| b != p.part && !boxes_beyond(body, parts[b].1, DEFAULT_REACH_MM);
            names.iter().any(|&b| near(b) && meets(body, &edges, p.index, &side, parts[b].1))
        });
        let mut nearest: Option<(f64, Sawn)> = None;
        for (e, (fs, _)) in edges.iter().enumerate() {
            let &[f, g] = fs.as_slice() else { continue };
            if !(if p.edge { e == p.index } else { fs.contains(&(p.index as u32)) }) {
                continue;
            }
            let end = [(f, g), (g, f)].into_iter().find_map(|(end, wall)| {
                let n = body.face_plane_normal(end as usize).ok().flatten()?.value;
                Some((end, n, skin(body, wall as usize)?))
            });
            let Some((end, n, wall)) = end else { continue };
            // the picked parts, else any beside the bar
            let picked_other = names.iter().copied().filter(|&b| b != p.part);
            let beside = (0..parts.len()).filter(|&b| b != p.part && !names.contains(&b));
            let beside = beside.filter(|&b| !with_another && !boxes_beyond(body, parts[b].1, DEFAULT_REACH_MM));
            let clicked = (p.edge || p.index != end as usize).then_some(wall);
            let Some(sawn) = picked_other.chain(beside).find_map(|b| standing([p.part, b], end, n, clicked, &edges, parts)) else { continue };
            let off = p.at.map_or(0.0, |q| dot(vsub(q, sawn.foot), n).abs());
            if nearest.as_ref().is_none_or(|(d, _)| off < *d) {
                nearest = Some((off, sawn));
            }
        }
        let Some((_, sawn)) = nearest else { continue };
        used[k] = true;
        let same = |x: &Sawn| x.parts[0] == sawn.parts[0] && dot(x.n, sawn.n) > 0.0 && dot(vsub(x.foot, sawn.foot), sawn.n).abs() <= TOUCH;
        if !all.iter().any(same) {
            all.push(sawn);
        }
    }
    for (k, p) in line.iter().enumerate().filter(|(_, p)| !p.edge) {
        let on = skin(parts[p.part].1, p.index);
        let under = |x: &Sawn| x.parts[1] == p.part && on.is_some_and(|on| same_axis(&x.on, &on));
        used[k] = used[k] || all.iter().any(under);
    }
    (all, used)
}

/// The flat end `end` (its way out `n`) of part `a` against a round face of part `b`: all of its rim lies
/// about one axis and lands on that face within a gap's reach. `clicked`: the skin picked, else the
/// bar's outside.
fn standing([a, b]: [usize; 2], end: u32, n: P3, clicked: Option<Bar>, edges: &[(Vec<u32>, Vec<Vec3>)], parts: &[(&str, &Body)]) -> Option<Sawn> {
    let (bar, other) = (parts[a].1, parts[b].1);
    let mut rim: Vec<P3> = Vec::new();
    let mut walls: Vec<Bar> = Vec::new();
    for (fs, points) in edges.iter().filter(|(fs, _)| fs.contains(&end)) {
        let wall = skin(bar, *fs.iter().find(|&&f| f != end)? as usize)?;
        if walls.iter().any(|w| !same_axis(w, &wall)) {
            return None;
        }
        if !walls.iter().any(|w| (w.2 - wall.2).abs() <= TOUCH) {
            walls.push(wall);
        }
        rim.extend(points.iter().map(|&p| arr(p)));
    }
    walls.sort_by(|x, y| y.2.total_cmp(&x.2));
    let wall = clicked.or_else(|| walls.first().copied())?;
    let behind = walls.iter().copied().find(|w| (w.2 - wall.2).abs() > TOUCH);
    let foot = *rim.first()?;
    let on = (0..other.face_count()).filter_map(|g| skin(other, g)).find(|on| {
        // the end's plane lies along the round face, a gap at most off its near side
        dot(on.1, n).abs() <= IN_LINE && (-TOUCH..=DEFAULT_REACH_MM).contains(&(dot(vsub(on.0, foot), n) - on.2))
    })?;
    let (centre, axis, radius) = on;
    let (deep, across) = (dot(vsub(centre, foot), n), cross(axis, n));
    let (mut most, mut along) = (deep - radius, [f64::INFINITY, f64::NEG_INFINITY]);
    let mut lands: Vec<Vec3> = Vec::with_capacity(rim.len());
    let mut wide = false;
    for &p in &rim {
        let w = vsub(p, centre);
        let (y, t) = (dot(w, across), dot(w, axis));
        if y.abs() > radius + TOUCH {
            // (nothing under it: as far off as the round part's sides are deep, and more)
            (wide, most) = (true, most.max(deep));
            along = [along[0].min(t), along[1].max(t)];
            continue;
        }
        let way = deep - (radius * radius - y * y).max(0.0).sqrt();
        most = most.max(way);
        along = [along[0].min(t), along[1].max(t)];
        lands.push(vadd(p, vscale(n, way)).into());
    }
    if lands.is_empty() || !other.points_within_faces(&lands, TOUCH).is_ok_and(|on| on.iter().all(|on| *on)) {
        return None;
    }
    // a bar wider than a round post, whose two sides are there; not one on a box's rounded corner
    if wide {
        let level = vadd(centre, vscale(axis, 0.5 * (along[0] + along[1])));
        let sides: Vec<Vec3> = [radius, -radius].iter().map(|&out| vadd(level, vscale(across, out)).into()).collect();
        if !other.points_within_faces(&sides, TOUCH).is_ok_and(|on| on.iter().all(|on| *on)) {
            return None;
        }
    }
    // it is the round part's outside, met from outside (not a bar inside a tube)
    let top = vadd(vadd(centre, vscale(axis, 0.5 * (along[0] + along[1]))), vscale(n, -radius));
    let face = other.face_within(top.into(), TOUCH).ok().flatten()?;
    let (_, out) = on_face(other, face, top, TOUCH)?;
    let inside = inner_point(bar, end as usize);
    (dot(out, n) < 0.0).then_some(Sawn { parts: [a, b], foot, n, inside, wall, behind, on, gap: [deep - radius, most], along, wide })
}

impl Sawn {
    /// The thinner of the two parts' thickness, a round bar as thick as it is wide, and the widest gap the
    /// fillet `s` may bridge between them.
    fn limit(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(f64, GapLimit)> {
        let round = 2.0 * self.wall.2.min(self.on.2);
        let t = self.parts.iter().filter_map(|&i| plate_thickness(parts[i].1)).fold(round, f64::min);
        Some((t, max_gap(s, Some(t))?))
    }

    /// Whether the gap grows past `limit` before the bar's sides.
    fn past(&self, limit: &GapLimit) -> bool {
        self.gap[1] > limit.mm + GAP_SLACK
    }

    /// `bar` carried on to the round part's skin, or by `reach` where that is less than its sides are off.
    fn closed(&self, bar: &Body, reach: f64) -> Option<Body> {
        let (centre, axis, radius) = self.on;
        let [_, most] = self.gap;
        // (no farther than the bar's rim stays in the round part)
        let past = if reach < most { reach } else { most + PAST.min(dot(vsub(centre, self.foot), self.n) - most).max(0.0) };
        let on = solidcraft_kernel::offset_faces(bar, &[self.inside?.into()], past).ok()?;
        let [from, to] = [self.along[0] - PAST, self.along[1] + PAST];
        let round = solidcraft_kernel::cylinder(vadd(centre, vscale(axis, from)).into(), axis.into(), radius, to - from).ok()?;
        solidcraft_kernel::boolean(&on, &round, BoolOp::Cut).ok()?
    }

    /// The edges on the skin `wall` of the bar `closed`, carried on by `reach`, that lie along the round
    /// part, with their middles; and the length round the bar without one, where its flat end still stands
    /// off the round part, and in all.
    fn roots(&self, closed: &Body, wall: &Bar, reach: f64) -> (Vec<(usize, P3)>, [f64; 2]) {
        let (mut roots, mut bare, mut whole) = (Vec::new(), 0.0, 0.0);
        for (e, (fs, points)) in closed.edge_faces_and_points().iter().enumerate() {
            let Some(p) = solidcraft_kernel::edge_middle(closed, e).ok().flatten().map(arr) else { continue };
            let deep = dot(vsub(p, self.foot), self.n);
            if off_skin(wall, p).abs() > TOUCH || !(-TOUCH..=reach + TOUCH).contains(&deep) {
                continue;
            }
            let length = partly_off::seen_length(points, self.n);
            if fs.iter().any(|&f| closed.planar_face(f as usize).is_some()) {
                bare += length;
                whole += length;
            } else if off_skin(&self.on, p).abs() <= TOUCH {
                roots.push((e, p));
                whole += length;
            }
        }
        (roots, [bare, whole])
    }
}

/// The fillet of `s` round each sawn end its picks name ([`found`]), whatever else they name built with
/// it. `None` where they name none.
pub(super) fn fillet(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let line = picked_as_saved(s, "line", parts).ok()?;
    let (all, used) = found(&line, parts);
    if all.is_empty() {
        return None;
    }
    let one = WeldSettings { both_sides: false, side: "arrow".into(), ..s.clone() };
    let arrow = || laid(&one, parts, &line, (all.as_slice(), used.as_slice()), false, curved);
    let other = || {
        // (the round part closes the bar's end: behind a solid bar's skin there is nothing)
        if all.iter().any(|x| x.behind.is_none()) {
            return Err(WeldBuildRefusal::Picks(NO_INSIDE));
        }
        laid(&one, parts, &line, (all.as_slice(), used.as_slice()), true, curved)
    };
    if !s.both_sides {
        return Some(if s.side == "other" { other() } else { arrow() });
    }
    Some(arrow().map(|mut built| {
        match other() {
            Ok(far) => add(&mut built, far),
            Err(why) => built.notices.push(WeldNotice::OtherSideNotBuilt { why: why.to_string() }),
        }
        built
    }))
}

/// The beads and notices of `far` with those of `built`.
fn add(built: &mut BuiltWeld, mut far: BuiltWeld) {
    // (where the beads stop, the weld list has each side's own length: not the bar's whole rim)
    lengths::courses_measured(built);
    lengths::courses_measured(&mut far);
    built.bodies.extend(far.bodies);
    for notice in far.notices {
        // (the Weld panel shows one side's courses, the arrow side's)
        let of_path = matches!(notice, WeldNotice::PathLength { .. } | WeldNotice::JointPaths { .. });
        if of_path || (!built.notices.contains(&notice) && !matches!(notice, WeldNotice::PathCourse { .. })) {
            built.notices.push(notice);
        }
    }
}

/// Adds to `built` the beads `more` of the other joints picked, built by themselves: one weld, on one side.
fn others_added(built: &mut BuiltWeld, mut more: BuiltWeld) {
    // (its lengths are cut along each course)
    let courses: Vec<WeldNotice> = more.notices.iter().filter(|n| matches!(n, WeldNotice::PathCourse { .. })).cloned().collect();
    lengths::courses_measured(built);
    lengths::courses_measured(&mut more);
    let ((mut paths, mut closed), (own, _)) = (paths_told(built), paths_told(&more));
    closed &= own.iter().all(|length| paths.iter().any(|longest| longest >= length));
    paths.extend(own);
    more.notices.retain(|n| !matches!(n, WeldNotice::JointPaths { .. }));
    gapped::one_path(built, &mut more);
    beads_added(built, Ok(more), true);
    built.notices.extend(courses);
    built.notices.retain(|n| !matches!(n, WeldNotice::JointPaths { .. }));
    if let Some(at) = built.notices.iter().position(|n| matches!(n, WeldNotice::PathLength { .. })) {
        built.notices.insert(at + 1, WeldNotice::JointPaths { lengths: paths, closed });
    }
}

/// Whether the picks of a fillet name sawn ends alone, each bead running closed round its bar, whole.
pub(super) fn closed_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.weld_type == "fillet"
        && row_of(s, 0.0, false).is_none()
        && picked_as_saved(s, "line", parts).is_ok_and(|line| {
            let (all, used) = found(&line, parts);
            let whole = |x: &Sawn| x.limit(s, parts).is_some_and(|(_, limit)| !x.past(&limit));
            !all.is_empty() && used.iter().all(|used| *used) && all.iter().all(whole)
        })
}

/// Whether the bead of fillet `s` stops short of going round a sawn end its picks name.
pub(super) fn stops_short(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let stops = |x: &Sawn| x.limit(s, parts).is_some_and(|(_, limit)| x.past(&limit));
    s.weld_type == "fillet" && picked_as_saved(s, "line", parts).is_ok_and(|line| found(&line, parts).0.iter().any(stops))
}

/// Why a fillet round the sawn ends `line` names has no other side, `Some(None)` where it has one (a
/// tube's inside); `None` where it names no sawn end.
pub(super) fn no_other_side(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Option<&'static str>> {
    let (all, _) = found(line, parts);
    (!all.is_empty()).then(|| all.iter().any(|x| x.behind.is_none()).then_some(NO_INSIDE))
}

/// One side of [`fillet`]: `behind`, round each tube's other skin, and on the other side of the other joints picked.
/// shortcut: a saved start is not read, From/To and lengths start where the coped bar's do; upgrade when
/// the Weld panel's start handle is asked for here.
fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    line: &[Picked],
    (all, used): (&[Sawn], &[bool]),
    behind: bool,
    curved: bool,
) -> Result<BuiltWeld> {
    let leg = fillet_leg(s).ok_or(WeldBuildRefusal::NoSize("a or z"))?;
    let mut bodies: Vec<Body> = parts.iter().map(|&(_, body)| body.clone()).collect();
    let (mut gap, mut thin): ([f64; 2], f64) = ([f64::INFINITY, 0.0], f64::INFINITY);
    // how far each bar is carried on, and the limit it stops at
    let mut reached: Vec<(f64, Option<GapLimit>)> = Vec::with_capacity(all.len());
    for x in all {
        let [least, most] = x.gap;
        let (t, limit) = x.limit(s, parts).ok_or(NOT_CLOSED)?;
        let stops = x.past(&limit);
        // (parts that touch cannot be moved closer: welded as far as the limit goes)
        if stops && least > GAP_SLACK {
            return Err(FilletRefusal::GapPastStandard { gap: most, limit: limit.mm, standard: limit.source }.into());
        }
        // (a round part so thin that a fillet may bridge the gap to its sides: past them there is nothing to weld to)
        if x.wide && !stops {
            return Err(NOT_CLOSED);
        }
        let reach = if stops { limit.mm } else { most };
        let bar = x.parts[0];
        bodies[bar] = x.closed(&bodies[bar], reach).ok_or(NOT_CLOSED)?;
        reached.push((reach, stops.then_some(limit)));
        (gap, thin) = ([gap[0].min(least.max(0.0)), gap[1].max(reach)], thin.min(t));
    }
    let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
    let at = |part: usize, edge: bool, index: usize, q: P3| WeldPick {
        point: None,
        edge: edge.then_some(q),
        face: (!edge).then_some(q),
        body: Some(parts[part].0.to_owned()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    };
    let mut picks: Vec<WeldPick> = Vec::new();
    let mut told: Vec<WeldNotice> = Vec::new();
    for (x, (reach, limit)) in all.iter().zip(&reached) {
        let (bar, wall) = (x.parts[0], if behind { x.behind.unwrap_or(x.wall) } else { x.wall });
        let (mut roots, length) = x.roots(&bodies[bar], &wall, *reach);
        // (the bead clicked is the first: its lengths start where the weld's do)
        if let Some(q) = line.first().and_then(|p| p.at) {
            roots.sort_by(|a, b| run_length([a.1, q]).total_cmp(&run_length([b.1, q])));
        }
        let feet = x.parts.map(|part| parts[part]);
        told.extend(limit.as_ref().and_then(|limit| partly_off::bare_told(s, length, feet, Some(wall.2), limit)));
        if roots.is_empty() {
            return Err(NOT_CLOSED);
        }
        picks.extend(roots.into_iter().map(|(e, p)| at(bar, true, e, p)));
    }
    // the picks of other joints, found again on a bar that has changed
    let mut others: Vec<WeldPick> = Vec::new();
    for (p, _) in line.iter().zip(used).filter(|(_, used)| !**used) {
        let (Some(q), body) = (p.at, now[p.part].1) else { continue };
        let index = if !all.iter().any(|x| x.parts[0] == p.part) {
            Some(p.index)
        } else if p.edge {
            body.nearest_edge(q.into(), GAP_SLACK).ok().flatten().map(|(e, _)| e)
        } else {
            body.face_within(q.into(), TOUCH).ok().flatten()
        };
        others.push(at(p.part, p.edge, index.ok_or(NOT_CLOSED)?, q));
    }
    // (a tube's other side is asked for by its other skin, theirs by the weld's side: built apart)
    let apart = if behind {
        others
    } else {
        picks.append(&mut others);
        Vec::new()
    };
    let mut asked = s.clone();
    asked.picks.insert("line".to_owned(), picks);
    asked.picks.remove("start");
    let stops = reached.iter().any(|(_, limit)| limit.is_some());
    if stops && row_of(s, 0.0, false).is_some() {
        return Err(IN_LENGTHS);
    }
    // (every edge that can carry a bead is picked: nothing to look for on round the bar)
    asked.all_around &= !(stops && (behind || used.iter().all(|used| *used)));
    if partly_off::grows(s, stops) {
        told.extend(carried::grown(&mut asked, gap, thin, leg));
    }
    let _asking = Asking::start(&now);
    let (mut built, _) = super::build_parts(&asked, &now, None, curved)?;
    if stops {
        // (the model's own rim runs on past the beads' ends)
        let courses = lengths::courses(&asked, &now, curved, &built);
        built.notices.retain(|n| !matches!(n, WeldNotice::PathCourse { .. }));
        built.notices.extend(courses);
    }
    built.notices.extend(told);
    if !apart.is_empty() {
        let count = apart.len();
        // (as large as on the arrow side, where one size is built for all the joints picked)
        let mut theirs = WeldSettings { side: "other".into(), size: asked.size, ..s.clone() };
        theirs.picks.insert("line".to_owned(), apart);
        theirs.picks.remove("start");
        match super::build_parts(&theirs, &now, None, curved) {
            Ok((more, _)) => others_added(&mut built, more),
            Err(why) if solidcraft_kernel::watch::cancelled() => return Err(why),
            // (picks that name no joint without the tube's)
            Err(WeldBuildRefusal::Picks(why)) if why != NO_INSIDE => built.notices.push(WeldNotice::PicksSkipped { count }),
            Err(why) => built.notices.push(WeldNotice::Curved(format!("a joint picked is not welded: {}", in_plain_words(&why)))),
        }
    }
    Ok(built)
}
