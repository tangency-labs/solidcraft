//! The feet of a part that stands a gap off a curved floor (a notched bracket or tube over a pipe): the flat faces beside the
//! wall clicked that look at it. One click means the foot nearest it, as over a flat floor, and the others are named; the one
//! with the smallest gap was welded, wherever the click was (W617).
//!
//! A From/To and lengths run on past the opening between the feet, all of them carried on to the floor ([`row_over_curved`],
//! W305). Where another foot touches the floor, the one clicked is laid all the same ([`beside_touching`]).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::super::meant::not_picked_long;
use super::super::one_face::along;
use super::super::{
    BuiltWeld, GAP_SLACK, NEIGHBOUR_REACH, OFF_JOINT, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, boxes_beyond, distances, dot,
    fillet_leg_at, holds, in_plain_words, nearest_face_of, nearest_point, on_face, openings, picked_as_saved, run_length, to_segment, vadd, vscale,
    vsub, vunit,
};
use super::{NOT_ON_FOOT, Path, laid_told, long, off, over_another, pieces_of};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::FilletNotice;
use crate::weld_fillet_apart::FilletRefusal;
use crate::weld_joints::{DEFAULT_REACH_MM, GapLimit};
use crate::weld_plug::inner_point;

/// How far past a foot's rim the metal beside it is looked for (mm): beside a sharp corner, and past one rounded up to 20 mm.
pub(super) const PAST_RIM: [f64; 2] = [0.5, 2.0];

/// A foot over a curved floor.
struct Foot {
    face: usize,
    /// How far off the floor its rim is where it is nearest; 0 for one that touches it all along the walls clicked.
    gap: f64,
    /// Its rim, in chords.
    rim: Vec<Path>,
    /// Its edges under the walls clicked, in chords.
    under: Vec<Path>,
}

impl Foot {
    fn touches(&self) -> bool {
        self.gap <= 0.0
    }
}

/// What a fillet's builder gives, `None` where the kernel does not make it.
type Laid = Option<Result<(BuiltWeld, Option<WeldPick>)>>;

/// The feet of part `part` over the part `floor`, beside its faces and edges in `line`. `None` where none is within `reach`.
fn feet(line: &[Picked], [part, floor]: [usize; 2], reach: f64, parts: &[(&str, &Body)]) -> Option<Vec<Foot>> {
    let pair = [part, floor];
    let (body, floor) = (parts[part].1, parts[floor].1);
    let edges = body.edge_faces_and_points();
    let around = |f: u32| edges.iter().enumerate().filter(move |(_, (faces, _))| faces.contains(&f));
    // the way face `f` looks and how far off the floor it is, where it is flat and looks at it; the place on its rim nearest the
    // floor, and how squarely it looks at the floor there (1: straight at it)
    let look = |f: u32| {
        let n = body.face_plane_normal(f as usize).ok().flatten()?.value;
        let rim: Vec<Vec3> = around(f).flat_map(|(_, (_, points))| points.iter().copied()).collect();
        let (at, gap) = rim.iter().zip(distances(floor, &rim)).min_by(|x, y| x.1.total_cmp(&y.1))?;
        let square = nearest_point(floor, arr(*at)).and_then(|(_, to)| vunit(vsub(to, arr(*at)))).map_or(0.0, |way| dot(way, n));
        (square > 0.5 && gap > GAP_SLACK).then_some((n, gap, arr(*at), square))
    };
    // (asked for a face up to three times below, each a distance of every point of its rim)
    let looked = RefCell::new(BTreeMap::new());
    let looks = |f: u32| *looked.borrow_mut().entry(f).or_insert_with(|| look(f));
    // the top of an opening, or a step: the metal goes on down past its rim
    let unread = Cell::new(false);
    let top = |f: u32, n: [f64; 3]| {
        let Some(inside) = inner_point(body, f as usize) else {
            unread.set(true);
            return false;
        };
        around(f).any(|(e, _)| {
            let Some(middle) = solidcraft_kernel::edge_middle(body, e).ok().flatten() else { return false };
            let out = [inside, arr(middle)];
            let below = |past: f64| vadd(openings::between(out, 1.0 + past / run_length(out)), vscale(n, 2.0 * TOUCH));
            PAST_RIM.into_iter().any(|past| holds(body, below(past)))
        })
    };
    let lies = |e: usize| {
        let mut at = edges.get(e).map(|(_, points)| points.clone()).unwrap_or_default();
        at.extend(solidcraft_kernel::edge_middle(body, e).ok().flatten());
        !at.is_empty() && distances(floor, &at).into_iter().all(|off| off <= GAP_SLACK)
    };
    let (mut walls, mut faces): (BTreeSet<u32>, BTreeSet<u32>) = (BTreeSet::new(), BTreeSet::new());
    for p in line.iter().filter(|p| p.part == part) {
        let own = if p.edge { edges.get(p.index)?.0.clone() } else { vec![p.index as u32] };
        // (an edge names the two faces beside it; one of a foot, its wall's other feet as well)
        if !p.edge || lies(p.index) || own.iter().any(|&f| looks(f).is_some()) {
            faces.extend(own.iter().flat_map(|&f| around(f)).flat_map(|(_, (beside, _))| beside.iter().copied()));
        }
        faces.extend(own.iter().copied());
        walls.extend(own);
    }
    let chords = |points: &[Vec3]| points.windows(2).map(|two| [arr(two[0]), arr(two[1])]).collect::<Vec<Path>>();
    // (a corner cut off a gusset is no foot: it is nearest the floor at the edge it rises from, and the face on that edge's other
    // side looks at the floor more squarely. 0.9: a foot on a flat floor may lean no more either)
    let seen: Vec<(u32, [f64; 3], f64)> = faces.iter().filter_map(|&f| looks(f).map(|(_, _, at, square)| (f, at, square))).collect();
    let on_rim = |f: u32, at: [f64; 3]| around(f).flat_map(|(_, (_, points))| chords(points)).any(|chord| to_segment(at, chord) <= TOUCH);
    for &(f, at, square) in &seen {
        if square <= 0.9 && seen.iter().any(|&(g, _, more)| more > square && on_rim(g, at)) {
            faces.remove(&f);
        }
    }
    let read = |f: u32| {
        let on_wall = |faces: &[u32]| faces.iter().any(|g| *g != f && walls.contains(g));
        let rim = around(f).flat_map(|(_, (_, points))| chords(points)).collect();
        let under: Vec<Path> = around(f).filter(|(_, (faces, _))| on_wall(faces)).flat_map(|(_, (_, points))| chords(points)).collect();
        // (one that touches may be round, coped to the floor)
        if !under.is_empty() && around(f).filter(|(_, (faces, _))| on_wall(faces)).all(|(e, _)| lies(e)) {
            return Some((false, Foot { face: f as usize, gap: 0.0, rim, under }));
        }
        let (n, gap, ..) = looks(f)?;
        Some((top(f, n), Foot { face: f as usize, gap, rim, under }))
    };
    let mut found: Vec<(bool, Foot)> = faces.into_iter().filter_map(read).collect();
    // (a step's top may be among them: no bead on it as on a foot)
    if unread.get() {
        return None;
    }
    if found.iter().any(|(top, foot)| !top && foot.gap <= reach) {
        found.retain(|(top, _)| !top);
    }
    // (nor is one that stands on a pad over the floor, beside another one: its joint is with the pad)
    let on_a_pad = |foot: &Foot| {
        let down = body.face_plane_normal(foot.face).ok().flatten().map(|n| n.value);
        let under = body.point_inside_face(foot.face).ok().map(arr);
        under.zip(down).is_some_and(|(under, down)| over_another(parts, pair, under, down, 0.0))
    };
    if found.len() > 1 && found.iter().any(|(_, foot)| foot.gap <= reach && !on_a_pad(foot)) {
        found.retain(|(_, foot)| !on_a_pad(foot));
    }
    if !found.iter().any(|(_, foot)| foot.gap <= reach) {
        return None;
    }
    // (a foot that touches with several faces, one beside the next, is one)
    let beside = |a: usize, b: usize| edges.iter().any(|(faces, _)| [a, b].iter().all(|f| faces.contains(&(*f as u32))));
    let mut feet: Vec<Foot> = Vec::new();
    for (_, foot) in found {
        match feet.iter_mut().find(|one| one.touches() && foot.touches() && beside(one.face, foot.face)) {
            Some(one) => {
                one.rim.extend(foot.rim);
                one.under.extend(foot.under);
            }
            None => feet.push(foot),
        }
    }
    Some(feet)
}

/// The foot of `feet` nearest `q`; of two as near, the one less far off the floor.
fn nearest(feet: &[Foot], q: [f64; 3]) -> Option<usize> {
    let away: Vec<f64> = feet.iter().map(|foot| foot.rim.iter().map(|&chord| to_segment(q, chord)).fold(f64::INFINITY, f64::min)).collect();
    let least = away.iter().copied().fold(f64::INFINITY, f64::min);
    (0..feet.len()).filter(|&k| away[k] <= least + TOUCH).min_by(|&x, &y| feet[x].gap.total_cmp(&feet[y].gap))
}

/// Which of `feet` of part `part` the fillet `s` is asked on: the ones its clicks are nearest, all around every one.
fn meant(s: &WeldSettings, parts: &[(&str, &Body)], part: usize, feet: &[Foot]) -> BTreeSet<usize> {
    // the clicks as they were saved: a lone one was put at the nearest foot found, which need not be the one clicked (W560).
    // (a face picked with an edge only names the joint, W348)
    let saved = picked_as_saved(s, "line", parts).unwrap_or_default();
    let clicks = |edge: bool| saved.iter().filter(|p| p.part == part && p.edge == edge).filter_map(|p| p.at).collect::<Vec<[f64; 3]>>();
    let at = Some(clicks(true)).filter(|at| !at.is_empty()).unwrap_or_else(|| clicks(false));
    let mut meant: BTreeSet<usize> = if s.all_around {
        (0..feet.len()).filter(|&k| feet[k].gap <= NEIGHBOUR_REACH).collect()
    } else {
        at.into_iter().filter_map(|q| nearest(feet, q)).collect()
    };
    if meant.is_empty() {
        meant.extend((0..feet.len()).min_by(|&x, &y| feet[x].gap.total_cmp(&feet[y].gap)));
    }
    meant
}

/// Whether `n` says how long a path is, or what is laid of it.
pub(super) fn of_the_path(n: &WeldNotice) -> bool {
    matches!(n, WeldNotice::PathLength { .. } | WeldNotice::FootLaid { .. } | WeldNotice::Fillet(FilletNotice::StopsAtGap { .. }))
}

/// Adds the notices `more` to `told` that are not there yet.
fn tell(told: &mut Vec<WeldNotice>, more: impl IntoIterator<Item = WeldNotice>) {
    for notice in more {
        if !told.contains(&notice) {
            told.push(notice);
        }
    }
}

/// `built` on `foot` alone: with others of `feet` touching the floor the builder lays those as well, all of the joint that touches.
fn on_foot_alone(built: BuiltWeld, foot: &Foot, feet: &[Foot], leg: f64) -> BuiltWeld {
    let touching: Vec<Path> = feet.iter().filter(|other| other.touches()).flat_map(|other| other.under.iter().copied()).collect();
    if touching.is_empty() {
        return built;
    }
    let reach = leg + foot.gap;
    let own = |piece: &Body| {
        let away = off(piece, &foot.under, reach);
        away <= reach && away <= off(piece, &touching, away + TOUCH)
    };
    let bodies = built.bodies.iter().flat_map(pieces_of).filter(own).collect();
    let mut notices: Vec<WeldNotice> = built.notices.into_iter().filter(|n| !of_the_path(n)).collect();
    notices.push(WeldNotice::PathLength { length: long(&foot.under) });
    BuiltWeld { bodies, notices }
}

/// Lays the fillet `s` on each foot clicked of the one of `pair` that stands over the other, by `lay`: that part and the
/// other, the foot's face and how far off it stands, and the picks of `line` that mean it. All around: on every foot. The others
/// are told, and a foot clicked past `limit` too, or refused where no other one was. One that touches the floor is not laid
/// here ([`beside_touching`]). `None` where neither has a foot within it.
pub(in crate::weld_build) fn over_curved(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    line: &[Picked],
    limit: GapLimit,
    lay: impl Fn([usize; 2], (usize, f64), &[Picked]) -> Laid,
) -> Laid {
    let reach = limit.mm + GAP_SLACK;
    let [one, two] = pair;
    let (order, feet) = [[one, two], [two, one]].into_iter().find_map(|order| Some((order, feet(line, order, reach, parts)?)))?;
    let part = order[0];
    let meant = meant(s, parts, part, &feet);
    let touched = meant.iter().any(|&k| feet[k].touches());
    let leg = fillet_leg_at(s, parts).unwrap_or(0.0) + TOUCH;
    let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let mut bare: Vec<Option<WeldBuildRefusal>> = Vec::new();
    let mut laid: Vec<f64> = Vec::new();
    for &k in &meant {
        let Foot { face, gap, .. } = feet[k];
        if feet[k].touches() {
            continue;
        }
        if gap > reach {
            bare.push(Some(FilletRefusal::GapPastStandard { gap, limit: limit.mm, standard: limit.source }.into()));
            continue;
        }
        let mut own: Vec<Picked> = line.iter().filter(|p| p.part != part || p.at.is_some_and(|q| nearest(&feet, q) == Some(k))).copied().collect();
        // (the wall behind is named by one point, wherever the feet clicked are)
        if own.iter().all(|p| p.part != part) {
            own = line.to_vec();
        }
        match lay(order, (face, gap), &own) {
            Some(Ok((built, _))) => {
                let built = on_foot_alone(built, &feet[k], &feet, leg);
                if built.bodies.is_empty() {
                    bare.push(None);
                    continue;
                }
                laid.push(long(&feet[k].under));
                all.bodies.extend(built.bodies);
                tell(&mut all.notices, built.notices);
            }
            Some(Err(why)) => bare.push(Some(why)),
            None => bare.push(None),
        }
    }
    // (several feet: the weld is as long as its beads together)
    if laid.len() > 1 && !s.all_around {
        let length = laid.iter().sum();
        all.notices.retain(|n| !of_the_path(n));
        all.notices.extend([WeldNotice::PathLength { length }, laid_told(1, laid.len(), length)]);
    }
    if all.bodies.is_empty() && !bare.is_empty() && !touched {
        return bare.into_iter().flatten().next().map(Err);
    }
    for why in bare {
        tell(&mut all.notices, [bare_told(&why.unwrap_or(NOT_ON_FOOT))]);
    }
    if !s.all_around {
        // (the feet that touch are laid together)
        let left = |(k, foot): &(usize, &Foot)| !meant.contains(k) && foot.gap <= DEFAULT_REACH_MM && !(touched && foot.touches());
        all.notices.extend(not_picked_long(&feet.iter().enumerate().filter(left).map(|(_, foot)| long(&foot.under)).collect::<Vec<f64>>()));
    }
    Some(Ok((all, None)))
}

/// The words before the reason why a foot clicked has no bead.
const BARE: &str = "A foot clicked carries no bead:";

fn bare_told(why: &WeldBuildRefusal) -> WeldNotice {
    WeldNotice::Curved(format!("{BARE} {}", in_plain_words(why)))
}

/// The joint the flat face `p`, clicked at `at`, makes with a curved floor that its foot touches or stands no further off than a fillet
/// bridges: the wall just over its foot nearest the click, and the floor beside it. (Between two flat faces it is found by its edge,
/// and a round wall by its foot's rim: [`super::super::one_face`].)
pub(in crate::weld_build) fn under(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    let body = parts[p.part].1;
    body.planar_face(p.index)?;
    let near = |floor: &usize| *floor != p.part && !boxes_beyond(body, parts[*floor].1, DEFAULT_REACH_MM);
    let joint = |o: usize| {
        let feet = feet(&[*p], [p.part, o], DEFAULT_REACH_MM, parts)?;
        let foot = &feet[nearest(&feet, at)?];
        let away = |chord: &Path| to_segment(at, *chord);
        let edge = *foot.under.iter().min_by(|x, y| away(x).total_cmp(&away(y)))?;
        let q = along(edge, at);
        let (_, out) = on_face(body, p.index, q, TOUCH)?;
        let (_, on) = nearest_point(parts[o].1, vadd(q, vscale(out, OFF_JOINT)))?;
        let (_, face) = nearest_face_of(parts[o].1, on)?;
        if parts[o].1.planar_face(face).is_some() {
            return None;
        }
        // up the wall, off the joint
        let (_, up) = on_face(parts[o].1, face, on, TOUCH)?;
        let (wall, _) = on_face(body, p.index, vadd(q, vscale(up, OFF_JOINT)), 2.0 * OFF_JOINT)?;
        let floor = Picked { part: o, index: face, at: Some(on), edge: false };
        Some((away(&edge), [Picked { at: Some(wall), ..*p }, floor]))
    };
    (0..parts.len()).filter(near).filter_map(joint).min_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, pair)| pair)
}

/// Whether the clicks `at` on face `face` of part `part` mean the same foot of it over a curved floor; true where it has one.
pub(super) fn one_foot(parts: &[(&str, &Body)], part: usize, face: usize, at: [[f64; 3]; 2]) -> bool {
    let line = [Picked { part, index: face, at: None, edge: false }];
    let near = |&floor: &usize| floor != part && !boxes_beyond(parts[part].1, parts[floor].1, DEFAULT_REACH_MM);
    let mut read = (0..parts.len()).filter(near).filter_map(|floor| feet(&line, [part, floor], DEFAULT_REACH_MM, parts));
    // (the feet that touch are welded together, whichever is clicked)
    let same = |feet: &[Foot], [one, two]: [Option<usize>; 2]| {
        let touches = |k: Option<usize>| k.and_then(|k| feet.get(k)).is_some_and(Foot::touches);
        one == two || (touches(one) && touches(two))
    };
    read.all(|feet| same(&feet, at.map(|q| nearest(&feet, q))))
}
