//! One click on a joint that openings in the standing part cut into feet welds the foot nearest it, the
//! others told (W501, B18-U1; AlexanderMech, 22 Dec 2026): a bracket's flat front on two feet, a web with a
//! mouse hole at its foot. Several clicks weld each foot clicked. All around, a From/To and intermittent
//! lengths are laid on the whole joint (W305).
//!
//! The joint is built whole and the other feet's beads are taken out of it ([`only_clicked`]). Where one of those
//! feet refuses the weld or makes it smaller, it is laid on the feet clicked alone ([`freed`], W516). Where only
//! feet nobody clicked take a bead, it is refused (W560).
//!
//! The feet of one wall may stand at unequal heights ([`one_wall`]), and over a curved floor ([`curved_floor`]): W617.
//!
//! An opening in the floor parts no feet: the wall stands on over it, and its bead stops there and goes on.
//!
//! A round foot is read by its arcs ([`round`]), a wall over bends lying on the floor by the heel nearest the
//! click ([`bends::heels_clicked`], W536).
//! shortcut: what a foot not clicked does to the size is undone ([`freed`]) on straight joints only.

use super::{NEIGHBOUR_REACH, WeldBuildRefusal, bends, box_beyond, foot_off, holds, kept, vadd, vscale, vsub};
use std::collections::BTreeSet;

use solidcraft_kernel::bead::JointRead;
use solidcraft_kernel::{Body, EdgeCurveKind, PointClass, affine};

use super::{
    Picked, TOUCH, WeldNotice, arr, distance_within, fillet_joints, joint_faces, one_face, openings, run_length, side_foot, standing_first,
    to_segment,
};
use crate::weld_fillet::FilletNotice;
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, corners_within, find_joints};

mod curved_floor;

pub(super) use curved_floor::{over_curved, under};

/// A straight stretch of a joint, by its ends.
type Path = [[f64; 3]; 2];
/// The stretches of a joint on one foot of its standing part; an arc by its chords.
type Foot = Vec<Path>;
/// The two points naming a joint, and for each the part, the face and the face's normal ([`joint_faces`]).
type Named = ([[f64; 3]; 2], [(usize, usize, [f64; 3]); 2]);

/// How long `paths` are together.
fn long(paths: &[Path]) -> f64 {
    paths.iter().map(|&path| run_length(path)).sum()
}

/// What is told of joint `joint` with a bead `length` long in `stretches` pieces on the feet welded: the weld
/// list reads its length there.
fn laid_told(joint: usize, stretches: usize, length: f64) -> WeldNotice {
    if stretches > 1 { WeldNotice::Fillet(FilletNotice::StopsAtGap { joint, stretches, length }) } else { WeldNotice::FootLaid { length } }
}

/// Why a fillet is refused that lies on none of the feet clicked, where the gap builder does not say it ([`refusal`]).
const NOT_ON_FOOT: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "a bead of this shape is not laid on the foot clicked, only on another one in line with it: click that one, or weld this one with a flat or convex face and square ends",
);

/// The pieces of the bead `body` that hang together.
fn pieces_of(body: &Body) -> Vec<Body> {
    body.lumps().ok().filter(|lumps| lumps.len() > 1).unwrap_or_else(|| vec![body.clone()])
}

/// The straight corners between the faces of the joint `named`, of two parts, also where they stand further apart
/// than a fillet bridges (a leaning wall's far foot, however far off it is).
fn far_off(named: &Named, parts: &[(&str, &Body)]) -> Vec<FoundJoint> {
    let [a, b] = named.1.map(|(part, ..)| part);
    if a == b {
        return Vec::new();
    }
    // (no foot: a side of the wall, which rises from the floor)
    let rises = |j: &FoundJoint| (j.gap[1] - j.gap[0]).abs() > 0.5 * run_length(j.path);
    let within = |reach: f64| {
        let mut found = corners_within([parts[a].1, parts[b].1], reach).unwrap_or_default();
        found.retain(|j| of_joint(named, j) && !rises(j));
        found
    };
    let found = within(NEIGHBOUR_REACH);
    match furthest(named, &found, parts) {
        Some(off) if off > NEIGHBOUR_REACH => within(off + TOUCH),
        _ => found,
    }
}

/// How far off the floor of the joint `named` the last foot of its leaning wall ends: the wall's edges in line with the
/// lowest foot of `found` (W631). `None` where all of them stand level: the others in line are as near.
fn furthest(named: &Named, found: &[FoundJoint], parts: &[(&str, &Body)]) -> Option<f64> {
    let foot = found.iter().filter(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH).min_by(|x, y| least(x).total_cmp(&least(y)))?;
    let wall = foot.edge.0;
    let ((part, side, _), floor) = (named.1[wall], 1 - wall);
    // (its line, on past both ends of any wall)
    let line = [-1e3, 1e3].map(|t| openings::between(foot.path, t));
    let edges = parts[part].1.edge_faces_and_points();
    let own = edges.iter().filter(|(faces, _)| faces.contains(&(side as u32))).flat_map(|(_, points)| points).map(|p| arr(*p));
    own.filter(|q| to_segment(*q, line) <= TOUCH).map(|q| affine::distance_along(named.0[floor], named.1[floor].2, q)).reduce(f64::max)
}

/// How far the nearer end of `j` stands off.
fn least(j: &FoundJoint) -> f64 {
    j.gap[0].min(j.gap[1])
}

/// How far off the floor of the joint `named` a place lies: the gap there, on an edge of the standing part.
fn off_floor(named: &Named, parts: &[(&str, &Body)]) -> impl Fn([f64; 3]) -> f64 + use<> {
    let floor = standing(named, parts)[1];
    let (at, up) = (named.0[floor], named.1[floor].2);
    move |q| affine::distance_along(at, up, q)
}

/// Whether the clicks `at` on face `face` of part `name` mean the same foot of a fillet's joint; true where
/// they name no joint, or two joints: a second click there is the face clicked again. So it is, unless the face
/// is picked `alone`, on the part the other stands on: its clicks choose no foot beside other picks ([`clicks`]).
pub fn one_foot_clicked(parts: &[(&str, &Body)], name: &str, face: usize, at: [[f64; 3]; 2], alone: bool) -> bool {
    let Some(part) = parts.iter().position(|(n, _)| *n == name) else { return true };
    // (a wall over a bend that a cutout parts: the heel nearest each click)
    let [[one, _], [two, _]] = at.map(|q| bends::heels_clicked(&[Picked { part, index: face, at: Some(q), edge: false }], parts));
    if !one.is_empty() && !two.is_empty() {
        return one.iter().any(|heel| two.contains(heel));
    }
    let named = |q: [f64; 3]| {
        let line = vec![Picked { part, index: face, at: Some(q), edge: false }];
        let line = one_face::near_the_joint(side_foot::by_feet(line, parts), parts);
        joint_faces(fillet_joints(&line, parts).0.first()?, parts)
    };
    let [Some(one), Some(two)] = at.map(named) else { return curved_floor::one_foot(parts, part, face, at) };
    let (stands, side, _) = one.1[standing(&one, parts)[0]];
    if key(&one) != key(&two) || (!alone && (stands, side) != (part, face)) {
        return true;
    }
    let lines = feet_off(&one, parts);
    if lines.is_empty() {
        return curved_floor::one_foot(parts, part, face, at);
    }
    let off = off_floor(&one, parts);
    nearest(&lines, at[0], &off) == nearest(&lines, at[1], &off)
}

/// The two faces (part, face) of a joint, whichever was named first.
fn key((_, on): &Named) -> [(usize, usize); 2] {
    let mut key = on.map(|(part, face, _)| (part, face));
    key.sort_unstable();
    key
}

/// The stretches `joints` of the joint between two faces, less the tops of openings: the edge over an opening no higher than
/// a gap a weld fills is found as a stretch across that gap, on a line of its own (W559). A top reaches the sides of its
/// opening, over a corner no rounder than the opening is high; a shorter foot stands clear of them.
pub(super) fn on_feet(joints: Vec<FoundJoint>) -> Vec<FoundJoint> {
    let off = |j: &FoundJoint| j.gap[0].max(j.gap[1]);
    let mut tops: BTreeSet<usize> = BTreeSet::new();
    for before in &joints {
        let line = openings::mates(&joints, before);
        let Some([one, two]) = line.windows(2).find(|two| two[0].path == before.path).map(|two| [&two[0], &two[1]]) else { continue };
        let (sides, low) = ([one.path[1], two.path[0]], off(one).min(off(two)));
        let in_line = |j: &FoundJoint| line.iter().any(|on| to_segment(openings::between(j.path, 0.5), on.path) <= TOUCH);
        let top = |j: &FoundJoint| {
            let (rise, ends) = (off(j) - low, j.path);
            let reaches = |side: [f64; 3]| ends.iter().any(|&p| run_length([side, p]) <= std::f64::consts::SQRT_2 * rise + TOUCH);
            rise > TOUCH && sides.into_iter().all(reaches) && !in_line(j)
        };
        tops.extend(joints.iter().enumerate().filter(|(_, j)| top(j)).map(|(k, _)| k));
    }
    // (over an opening between feet of unequal height, on a line with neither: each of its ends reaches another lower one)
    let over_two = |j: &FoundJoint| {
        let reached = |end: [f64; 3]| {
            joints.iter().position(|low| {
                let rise = off(j) - off(low);
                rise > TOUCH && low.path.iter().any(|&p| run_length([end, p]) <= std::f64::consts::SQRT_2 * rise + TOUCH)
            })
        };
        matches!(j.path.map(reached), [Some(one), Some(two)] if one != two)
    };
    tops.extend(joints.iter().enumerate().filter(|(_, j)| over_two(j)).map(|(k, _)| k));
    joints.into_iter().enumerate().filter(|(k, _)| !tops.contains(k)).map(|(_, j)| j).collect()
}

/// The two faces of the joint `named`, the standing one first ([`standing_first`]). A wall in one part with its floor has
/// no foot to tell it by, and the top of a notch in it lay further off than the wall is thick: the floor was taken for the
/// wall (W560). There the wall is the face that the other one runs on behind. Between two parts, where no foot lies flat (a
/// wall that leans more than 2.5 degrees), it is the one whose edge lies in the joint.
fn standing(named: &Named, parts: &[(&str, &Body)]) -> [usize; 2] {
    let key = named.1.map(|(part, face, _)| (part, face));
    kept(
        parts,
        |a| a.standing.get(&key).copied(),
        |a, found| {
            a.standing.insert(key, found);
        },
        || standing_made(named, parts),
    )
}

/// [`standing`] worked out.
fn standing_made(named: &Named, parts: &[(&str, &Body)]) -> [usize; 2] {
    let (pair, on) = *named;
    let body = parts[on[0].0].1;
    if on[0].0 == on[1].0 && on.iter().all(|&(_, face, _)| body.planar_face(face).is_some()) {
        let edges = body.edge_faces_and_points();
        let shared = crate::weld_fillet::joint_edges(body, on[0].1, on[1].1).unwrap_or_default();
        let ends: Vec<Path> = shared
            .iter()
            .filter_map(|(edge, _)| edges.get(*edge))
            .filter_map(|(_, points)| Some([arr(*points.first()?), arr(*points.last()?)]))
            .collect();
        let runs_on = |wall: usize| {
            let ((_, _, out), (_, floor, up)) = (on[wall], on[1 - wall]);
            ends.iter().any(|&path| {
                // (from just inside the wall, over the floor, to its back, and a little past that)
                let middle = openings::between(path, 0.5);
                let from = vsub(vadd(middle, vscale(up, TOUCH)), vscale(out, TOUCH));
                let back = body.face_hits_by_ray(from, vscale(out, -1.0)).ok().and_then(|hits| hits.first().map(|hit| hit.distance));
                let behind = back.map(|thick| vsub(middle, vscale(out, thick + 3.0 * TOUCH)));
                let there = behind.and_then(|q| body.face_within(q.into(), TOUCH).ok().flatten());
                there.is_some_and(|f| f == floor || body.faces_flush_with(floor, &[f]).is_ok_and(|flush| !flush.is_empty()))
            })
        };
        match [runs_on(0), runs_on(1)] {
            [true, false] => return [0, 1],
            [false, true] => return [1, 0],
            _ => {}
        }
    }
    let flat = on.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some());
    if flat && on[0].0 != on[1].0 && (0..2).all(|wall| foot_off(pair, on, wall, parts) > TOUCH) {
        let joints = far_off(named, parts);
        if let Some(joint) = joints.iter().min_by(|x, y| least(x).total_cmp(&least(y))) {
            return if joint.edge.0 == 0 { [0, 1] } else { [1, 0] };
        }
    }
    standing_first(pair, on, parts)
}

/// Whether `j`, found between the two parts of the joint `named` in its order, is a straight inside corner of its faces.
fn of_joint((_, [a, b]): &Named, j: &FoundJoint) -> bool {
    j.kind == JointKind::InsideCorner && j.arc.is_none() && j.faces.iter().all(|f| f.face == if f.part == 0 { a.1 } else { b.1 })
}

/// The straight inside corners found between the faces of the joint `named`, of two parts; of a leaning wall also those that
/// start within a fillet's reach and end past it.
fn stretches(named: &Named, parts: &[(&str, &Body)]) -> Vec<FoundJoint> {
    let [a, b] = named.1.map(|(part, ..)| part);
    let mut found = find_joints([parts[a].1, parts[b].1], DEFAULT_REACH_MM).unwrap_or_default();
    found.retain(|j| of_joint(named, j));
    let flat = named.1.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some());
    if flat && (found.is_empty() || found.iter().any(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH)) {
        let mut more = far_off(named, parts);
        more.retain(|j| least(j) <= DEFAULT_REACH_MM && j.gap[0].max(j.gap[1]) > DEFAULT_REACH_MM);
        found.extend(more);
    }
    on_feet(found)
}

/// The straight stretches of the joint `named`, by the line they lie on and the foot of the standing part they
/// are on; a round foot that openings part as one line of its arcs ([`round::feet`]). An opening parts two feet
/// where nothing stands in it: no wall over a hole in the floor, no rib crossing the joint.
fn feet(named: &Named, parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    let (pair, on) = *named;
    let [a, b] = on.map(|(part, face, _)| (part, face));
    let one_part = a.0 == b.0;
    let pieces: Vec<JointRead> = if one_part {
        let body = parts[a.0].1;
        let edges = body.edge_faces_and_points();
        let read = |(edge, _): (usize, [usize; 2])| {
            let (_, points) = edges.get(edge).filter(|_| matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line))?;
            let ends = [arr(*points.first()?), arr(*points.last()?)];
            Some(JointRead { ends, length: run_length(ends) })
        };
        crate::weld_fillet::joint_edges(body, a.1, b.1).unwrap_or_default().into_iter().filter_map(read).collect()
    } else {
        openings::runs(&stretches(named, parts))
    };
    let [stand, seat] = standing_first(pair, on, parts).map(|k| on[k]);
    let wall = parts[stand.0].1;
    let stands_on = |[p, q]: Path| {
        let middle = openings::between([p, q], 0.5);
        // (one part's own floor is there in any opening: its wall, or metal over both)
        if one_part
            && (wall.point_lies_on_face(stand.1, middle.into(), TOUCH).ok().flatten().is_some()
                || matches!(wall.classify_point(middle.into()), Ok(PointClass::Inside)))
        {
            return true;
        }
        // (as far off the joint's line as the wall is beside the opening, across a gap)
        let reach = [p, q].map(|end| distance_within(wall, end, DEFAULT_REACH_MM)).into_iter().fold(0.0, f64::max) + TOUCH;
        parts.iter().enumerate().any(|(i, (_, body))| i != seat.0 && distance_within(body, middle, reach) <= reach)
    };
    let by_foot = |line: Vec<Path>| {
        let mut feet: Vec<Foot> = Vec::new();
        for path in line {
            match feet.last_mut() {
                Some(foot) if foot.last().is_some_and(|last| stands_on([last[1], path[0]])) => foot.push(path),
                _ => feet.push(vec![path]),
            }
        }
        feet
    };
    openings::lines(&pieces).into_iter().map(by_foot).collect()
}

/// How far off the floor (`off`, [`off_floor`]) a foot stands that is level over it; `None` for one that leans or is sunk in it.
fn height(foot: &[Path], off: &dyn Fn([f64; 3]) -> f64) -> Option<f64> {
    let first = off(foot.first()?[0]);
    (first >= -TOUCH && foot.iter().flatten().all(|&p| (off(p) - first).abs() <= TOUCH)).then_some(first)
}

/// `lines` ([`in_feet`]) with the level feet of one wall that stand at unequal heights in one line, in order along it: one
/// touches the floor, the next was cut 1 mm short (W617). As lines of their own each was taken for clicked. A step beside a lower
/// foot, and the top of an opening, are none: the wall goes on down past their end.
/// Nor is a foot on a pad of its own ([`on_a_pad`]).
fn one_wall(named: &Named, lines: Vec<Vec<Foot>>, parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    if lines.len() < 2 {
        return lines;
    }
    let off = off_floor(named, parts);
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let step = |foot: &Foot| {
        let Some((&[from, _], &[_, to])) = foot.first().zip(foot.last()) else { return false };
        // (just under the foot and inside the wall's face)
        let past = |run: Path, by: f64| vsub(openings::between(run, 1.0 + by / run_length(run)), vscale(vadd(seat.2, stand.2), 2.0 * TOUCH));
        [[from, to], [to, from]].into_iter().any(|run| curved_floor::PAST_RIM.into_iter().any(|by| holds(parts[stand.0].1, past(run, by))))
    };
    let own = |foot: &Foot| height(foot, &off).is_some_and(|high| high <= TOUCH || !(step(foot) || on_a_pad(named, foot, high, parts)));
    if lines.iter().filter(|line| line.iter().any(own)).count() < 2 {
        return lines;
    }
    let (mut wall, mut out): (Vec<Foot>, Vec<Vec<Foot>>) = (Vec::new(), Vec::new());
    for line in lines {
        let (feet, rest): (Vec<Foot>, Vec<Foot>) = line.into_iter().partition(own);
        wall.extend(feet);
        if !rest.is_empty() {
            out.push(rest);
        }
    }
    let Some(&[from, to]) = wall.first().and_then(|foot| foot.first()) else { return out };
    let way = affine::translated_point(to, from.map(|v| -v));
    let along = |p: [f64; 3]| affine::distance_along(from, way, p);
    for foot in &mut wall {
        if foot.first().is_some_and(|&[a, b]| along(b) < along(a)) {
            foot.reverse();
            foot.iter_mut().for_each(|path| path.reverse());
        }
    }
    let start = |foot: &Foot| foot.first().map_or(0.0, |path| along(path[0]));
    wall.sort_by(|x, y| start(x).total_cmp(&start(y)));
    out.insert(0, wall);
    out
}

/// Whether the foot `foot`, `high` over the floor of the joint `named`, stands on something else there: a pad laid on the floor, or a
/// step of the floor's own part. It is not cut short, its joint is with that.
fn on_a_pad(named: &Named, foot: &Foot, high: f64, parts: &[(&str, &Body)]) -> bool {
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let down = vscale(seat.2, -1.0);
    // (just inside the wall's face)
    let under = |path: Path| vsub(openings::between(path, 0.5), vscale(stand.2, 2.0 * TOUCH));
    foot.iter().all(|&path| over_another(parts, [stand.0, seat.0], under(path), down, high))
}

/// Whether the place `under` of a part's underside that looks `down` has something else under it than the floor it is measured from, no
/// further off than a fillet bridges: a part that is neither of `pair` (that part and the floor's) and comes before the floor, or a face
/// of the floor's own part nearer than `high`.
fn over_another(parts: &[(&str, &Body)], pair: [usize; 2], under: [f64; 3], down: [f64; 3], high: f64) -> bool {
    // (from just inside the foot: what it stands on lies in its very face)
    let from = vsub(under, vscale(down, TOUCH));
    let reach = DEFAULT_REACH_MM + TOUCH;
    let first = |body: &Body| body.face_hits_by_ray(from, down).ok().and_then(|hits| hits.first().map(|hit| hit.distance));
    let floor = first(parts[pair[1]].1).unwrap_or(f64::INFINITY);
    let before = |body: &Body| !box_beyond(body, from, reach) && first(body).is_some_and(|off| off <= reach && off + TOUCH < floor);
    (floor <= reach && floor < high) || parts.iter().enumerate().any(|(i, (_, body))| !pair.contains(&i) && before(body))
}

/// [`feet`], of a leaning wall with those further off than a fillet bridges, in line with one that is not: a click there
/// means that foot, though no bead reaches it (W584). So are those of a wall on feet of unequal height (W617).
fn feet_off(named: &Named, parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    let found = far_off(named, parts);
    let leans = found.iter().any(|j| (j.gap[1] - j.gap[0]).abs() > TOUCH);
    if !leans && found.iter().all(|j| least(j) <= DEFAULT_REACH_MM) {
        return feet(named, parts);
    }
    let off = off_floor(named, parts);
    let mut lines = one_wall(named, in_feet(named, &openings::runs(&on_feet(found)), parts), parts);
    lines.retain(|line| line.iter().flatten().flatten().any(|&p| off(p) <= DEFAULT_REACH_MM));
    // (none of them further off: the top of an opening is no foot)
    let far = |foot: &Foot| height(foot, &off).is_some_and(|high| high > DEFAULT_REACH_MM);
    if leans || lines.iter().flatten().any(far) { lines } else { feet(named, parts) }
}

/// The straight `pieces` of the joint `named` by their line and foot ([`feet`]).
fn in_feet(named: &Named, pieces: &[JointRead], parts: &[(&str, &Body)]) -> Vec<Vec<Foot>> {
    let [stand, seat] = standing(named, parts).map(|k| named.1[k]);
    let one_part = stand.0 == seat.0;
    let wall = parts[stand.0].1;
    let stands_on = |[p, q]: Path| {
        let middle = openings::between([p, q], 0.5);
        // (one part's own floor is there in any opening: its wall, or metal over both)
        if one_part
            && (wall.point_lies_on_face(stand.1, middle.into(), TOUCH).ok().flatten().is_some()
                || matches!(wall.classify_point(middle.into()), Ok(PointClass::Inside)))
        {
            return true;
        }
        // (as far off the joint's line as the wall is beside the opening, across a gap)
        let reach = [p, q].map(|end| distance_within(wall, end, DEFAULT_REACH_MM)).into_iter().fold(0.0, f64::max) + TOUCH;
        parts.iter().enumerate().any(|(i, (_, body))| i != seat.0 && distance_within(body, middle, reach) <= reach)
    };
    let by_foot = |line: Vec<Path>| {
        let mut feet: Vec<Foot> = Vec::new();
        for path in line {
            match feet.last_mut() {
                Some(foot) if foot.last().is_some_and(|last| stands_on([last[1], path[0]])) => foot.push(path),
                _ => feet.push(vec![path]),
            }
        }
        feet
    };
    openings::lines(pieces).into_iter().map(by_foot).collect()
}

/// The foot of `lines` nearest `q`: its line and its place on it. Of two as near, the one that stands less far off the
/// floor (`off`, [`off_floor`]), and of two level ones the first: the last digit chose (W560).
fn nearest(lines: &[Vec<Foot>], q: [f64; 3], off: &dyn Fn([f64; 3]) -> f64) -> Option<(usize, usize)> {
    let least = |values: Vec<f64>| values.into_iter().fold(f64::INFINITY, f64::min);
    let mut feet: Vec<((usize, usize), f64, f64)> = Vec::new();
    for (l, line) in lines.iter().enumerate() {
        for (k, foot) in line.iter().enumerate() {
            let far = least(foot.iter().map(|&path| to_segment(q, path)).collect());
            feet.push(((l, k), far, least(foot.iter().flatten().map(|&p| off(p)).collect())));
        }
    }
    let far = least(feet.iter().map(|foot| foot.1).collect());
    feet.retain(|foot| foot.1 <= far + TOUCH);
    let low = least(feet.iter().map(|foot| foot.2).collect());
    feet.iter().find(|foot| foot.2 <= low + TOUCH).map(|foot| foot.0)
}

/// How near the bead `piece` comes to the middle parts of `paths`, looked for within `reach`; 0 where one runs
/// in it.
fn off(piece: &Body, paths: &[Path], reach: f64) -> f64 {
    let places = paths.iter().flat_map(|&path| (2..=6).map(move |k| openings::between(path, f64::from(k) / 8.0)));
    places.map(|q| if piece.contains(q.into()) { 0.0 } else { distance_within(piece, q, reach) }).fold(f64::INFINITY, f64::min)
}
