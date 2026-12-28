//! A fillet round the end of a round bar or tube sawn off square and set against the side of a round one
//! (#24180 B30-3, a guard's rail on its post). They touch along one line only, and the gap between them
//! grows round the bar to its sides. The curved bead builder wants a bar coped to the round one it stands
//! on, so for it alone the bar is carried on into that one and cut off at its skin; the parts are only
//! read and nothing moves. The bead lies as round the coped bar, the root under it left open, and past
//! the standard's silent band both legs grow by the widest gap, the user told, as between flat faces
//! ([`crate::weld_fillet_apart`]).
//!
//! Not here: a bar wider than the round one, a flat bar or a box section, an end that touches at one
//! point only, a round one that is no cylinder.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface};

use super::crossing::{Bar, off_skin};
use super::{
    Asking, BuiltWeld, GAP_SLACK, NO_INSIDE, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, boxes_beyond, cross, dot, fillet_leg, level,
    named, on_face, picked_as_saved, row_of, vadd, vscale, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet_apart::{FilletNotice, FilletRefusal};
use crate::weld_joints::{DEFAULT_REACH_MM, max_gap};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

type P3 = [f64; 3];

/// How far past the widest gap the bar is carried into the other before it is cut off there (mm).
const PAST: f64 = 1.0;

/// Two directions along one line (or, near 0, square to each other).
const IN_LINE: f64 = 1e-6;

/// The bar cannot be carried on to the round one.
const NOT_CLOSED: WeldBuildRefusal =
    WeldBuildRefusal::NotBuiltYet("a fillet round this bar's sawn end: cope the bar to the round one, or cut its end square and clean");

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
}

/// The round skin of face `face`.
fn skin(body: &Body, face: usize) -> Option<Bar> {
    match face_surface(body, face)? {
        FaceSurface::Cylinder { origin, axis, radius } => Some((arr(origin), arr(axis.vec()), radius)),
        _ => None,
    }
}

/// Whether two skins lie about one axis.
fn same_axis(a: &Bar, b: &Bar) -> bool {
    dot(a.1, b.1).abs() > 1.0 - IN_LINE && off_skin(&(a.0, a.1, 0.0), b.0) <= TOUCH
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
            let beside = beside.filter(|&b| !boxes_beyond(body, parts[b].1, DEFAULT_REACH_MM));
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
    for &p in &rim {
        let w = vsub(p, centre);
        let (y, t) = (dot(w, across), dot(w, axis));
        if y.abs() > radius + TOUCH {
            return None;
        }
        let way = deep - (radius * radius - y * y).max(0.0).sqrt();
        most = most.max(way);
        along = [along[0].min(t), along[1].max(t)];
        lands.push(vadd(p, vscale(n, way)).into());
    }
    if lands.is_empty() || !other.points_within_faces(&lands, TOUCH).is_ok_and(|on| on.iter().all(|on| *on)) {
        return None;
    }
    // it is the round part's outside, met from outside (not a bar inside a tube)
    let top = vadd(vadd(centre, vscale(axis, 0.5 * (along[0] + along[1]))), vscale(n, -radius));
    let face = other.face_within(top.into(), TOUCH).ok().flatten()?;
    let (_, out) = on_face(other, face, top, TOUCH)?;
    let inside = inner_point(bar, end as usize);
    (dot(out, n) < 0.0).then_some(Sawn { parts: [a, b], foot, n, inside, wall, behind, on, gap: [deep - radius, most], along })
}

impl Sawn {
    /// `bar` carried on to the round part's skin.
    fn closed(&self, bar: &Body) -> Option<Body> {
        let (centre, axis, radius) = self.on;
        let [_, most] = self.gap;
        // (no farther than the bar's rim stays in the round part)
        let past = most + PAST.min(dot(vsub(centre, self.foot), self.n) - most).max(0.0);
        let on = solidcraft_kernel::offset_faces(bar, &[self.foot.into()], past).ok()?;
        let [from, to] = [self.along[0] - PAST, self.along[1] + PAST];
        let round = solidcraft_kernel::cylinder(vadd(centre, vscale(axis, from)).into(), axis.into(), radius, to - from).ok()?;
        solidcraft_kernel::boolean(&on, &round, BoolOp::Cut).ok()?
    }

    /// The edges of the carried bar `closed` along the round part, on its skin `wall`, with their middles.
    fn roots(&self, closed: &Body, wall: &Bar) -> Vec<(usize, P3)> {
        let edges = 0..closed.edge_faces_and_points().len();
        let middles = edges.filter_map(|e| Some((e, arr(solidcraft_kernel::edge_middle(closed, e).ok().flatten()?))));
        middles
            .filter(|&(_, p)| {
                let deep = dot(vsub(p, self.foot), self.n);
                off_skin(wall, p).abs() <= TOUCH && off_skin(&self.on, p).abs() <= TOUCH && (-TOUCH..=self.gap[1] + TOUCH).contains(&deep)
            })
            .collect()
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
            Ok(far) => {
                built.bodies.extend(far.bodies);
                for notice in far.notices {
                    if !built.notices.contains(&notice) {
                        built.notices.push(notice);
                    }
                }
            }
            Err(why) => built.notices.push(WeldNotice::OtherSideNotBuilt { why: why.to_string() }),
        }
        built
    }))
}

/// Whether the picks of a fillet name sawn ends alone, each bead running closed round its bar, whole.
pub(super) fn closed_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.weld_type == "fillet"
        && row_of(s, 0.0, false).is_none()
        && picked_as_saved(s, "line", parts).is_ok_and(|line| {
            let (all, used) = found(&line, parts);
            !all.is_empty() && used.iter().all(|used| *used)
        })
}

/// Why a fillet round the sawn ends `line` names has no other side, `Some(None)` where it has one (a
/// tube's inside); `None` where it names no sawn end.
pub(super) fn no_other_side(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Option<&'static str>> {
    let (all, _) = found(line, parts);
    (!all.is_empty()).then(|| all.iter().any(|x| x.behind.is_none()).then_some(NO_INSIDE))
}

/// One side of [`fillet`]: `behind`, round each tube's other skin.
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
    for x in all {
        let [least, most] = x.gap;
        // a round bar is as thick as it is wide
        let t = 2.0 * x.wall.2.min(x.on.2);
        let limit = max_gap(s, Some(t)).ok_or(NOT_CLOSED)?;
        // parts that touch cannot be moved closer: past the weld's own limit they are welded with the larger
        // legs a wide gap is made up for with (ISO 5817:2023 Table 1 row 3.2), up to AWS's widest
        let widest = (limit.mm.max(DEFAULT_REACH_MM), "AWS D1.1:2000 5.22.1, fillet weld assembly");
        let (mm, standard) = if least <= GAP_SLACK { widest } else { (limit.mm, limit.source) };
        if most > mm + GAP_SLACK {
            return Err(FilletRefusal::GapPastStandard { gap: most, limit: mm, standard }.into());
        }
        let bar = x.parts[0];
        bodies[bar] = x.closed(&bodies[bar]).ok_or(NOT_CLOSED)?;
        (gap, thin) = ([gap[0].min(least.max(0.0)), gap[1].max(most)], thin.min(t));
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
    for x in all {
        let (bar, wall) = (x.parts[0], if behind { x.behind.unwrap_or(x.wall) } else { x.wall });
        let roots = x.roots(&bodies[bar], &wall);
        if roots.is_empty() {
            return Err(NOT_CLOSED);
        }
        picks.extend(roots.into_iter().map(|(e, p)| at(bar, true, e, p)));
    }
    // the picks of other joints, found again on a bar that has changed
    for (p, _) in line.iter().zip(used).filter(|(_, used)| !**used) {
        let (Some(q), body) = (p.at, now[p.part].1) else { continue };
        let index = if !all.iter().any(|x| x.parts[0] == p.part) {
            Some(p.index)
        } else if p.edge {
            body.nearest_edge(q.into(), GAP_SLACK).ok().flatten().map(|(e, _)| e)
        } else {
            body.face_within(q.into(), TOUCH).ok().flatten()
        };
        picks.push(at(p.part, p.edge, index.ok_or(NOT_CLOSED)?, q));
    }
    let mut asked = s.clone();
    asked.picks.insert("line".to_owned(), picks);
    asked.picks.remove("start");
    let [smallest, largest] = gap;
    let mut told = None;
    let sizes = Sizes { t: thin, reach: Some(leg), ..Sizes::default() };
    if let Some(band) = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, level(s))
        && largest > band.silent + GAP_SLACK
    {
        for (key, by) in [("a", largest / std::f64::consts::SQRT_2), ("z", largest), ("z1", largest), ("z2", largest)] {
            if let Some(v) = asked.size.get_mut(key) {
                *v += by;
            }
        }
        let notice = FilletNotice::Gap { smallest, largest, band: band.silent, standard: band.source, asked: leg, legs: leg + largest };
        told = Some(WeldNotice::FilletApart(notice));
    }
    let _asking = Asking::start(&now);
    super::build_parts(&asked, &now, None, curved).map(|(mut built, _)| {
        built.notices.extend(told);
        built
    })
}
