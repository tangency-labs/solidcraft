//! A fillet from one face clicked away from its joint (W371): high up a web, on the top of a plate lying
//! on another, on a flange bent off the wall that stands there. The click is taken as the two faces of the
//! joint nearest it, each clicked beside that joint, so everything asked of the weld reads it as it reads
//! two faces picked there.

use std::collections::BTreeSet;

use solidcraft_kernel::Body;

use super::{
    EdgeCurveKind, NEIGHBOUR_REACH, OFF_JOINT, PICK_SNAP, Picked, TOUCH, arr, bar_beside, box_beyond, boxes_beyond, crossing, distance, dot,
    edge_as_faces, face_at, faces_meet, find_joints, joint_face, kept, let_in, lies_ahead, nearest_point, on_face, to_segment, vadd, vscale, vsub,
};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind};

/// The cosine from which two faces look the same way (a bend and the flat it runs into).
const SAME_WAY: f64 = 0.999;
/// The cosine from which two flat faces lie flat against each other, as [`joint_face`] has it.
const FLAT_AGAINST: f64 = 0.9;

/// The picks `line` of a fillet, with a click that names no joint where it is put at the joint it means:
/// one face alone, or the flat faces of two parts lying on each other (a pad's top and its plate's). Any
/// other picks, and those that mean none, as they are.
pub(super) fn near_the_joint(line: Vec<Picked>, parts: &[(&str, &Body)]) -> Vec<Picked> {
    if line.is_empty() || line.iter().any(|p| p.edge || p.at.is_none()) {
        return line;
    }
    let key: Vec<(usize, usize, Option<[u64; 3]>)> = line.iter().map(|p| (p.part, p.index, p.at.map(|a| a.map(f64::to_bits)))).collect();
    let again = key.clone();
    kept(
        parts,
        |a| a.near.get(&key).cloned(),
        |a, found| {
            a.near.insert(again, found);
        },
        || {
            let rims = if line.iter().all(|p| at_a_rim(p, parts)) { let_in::by_rims(&line, parts) } else { None };
            rims.or_else(|| moved(&line, parts).map(Vec::from)).unwrap_or_else(|| line.clone())
        },
    )
}

/// Whether [`let_in::by_rims`] can take the face `p`: a part across from the click stands out past an edge the face
/// shares with a flat one, level with a place just out past it. Asked first, the holes over every part near it are
/// read with several cuts each. (The ends of a hole a part stands in are flat, each looking the way out of it, to the
/// kernel's own tilt: far inside the [`TOUCH`] given here over what is asked there.)
fn at_a_rim(p: &Picked, parts: &[(&str, &Body)]) -> bool {
    let body = parts[p.part].1;
    let at = p.at.filter(|_| body.planar_face(p.index).is_some());
    let Some((v, n)) = at.and_then(|at| on_face(body, p.index, at, PICK_SNAP)) else { return false };
    let mut past: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for (index, (faces, _)) in body.edge_faces_and_points().iter().enumerate() {
        if !faces.contains(&(p.index as u32)) {
            continue;
        }
        for end in faces.iter().map(|&f| f as usize).filter(|&f| f != p.index) {
            let Some(out) = body.face_plane_normal(end).ok().flatten().map(|n| n.value) else { continue };
            let Some(rim) = body.closest_to_point(&[], &[index], v).ok().flatten() else { continue };
            past.push((vadd(rim.to, vscale(out, OFF_JOINT)), out));
        }
    }
    let reach = DEFAULT_REACH_MM + TOUCH;
    let stands = |other: &Body, (q, out): ([f64; 3], [f64; 3])| {
        !box_beyond(other, q, reach) && nearest_point(other, q).is_some_and(|(off, w)| off <= reach && dot(vsub(w, q), out).abs() <= 2.0 * TOUCH)
    };
    let mut others = parts.iter().enumerate().filter(|&(o, _)| o != p.part).map(|(_, (_, other))| *other);
    others.any(|other| past.iter().any(|&at| stands(other, at)) && lies_ahead(other, v, n))
}

fn moved(line: &[Picked], parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    match *line {
        [p] => {
            let at = p.at?;
            if names_its_joint(&p, at, parts) {
                return off_a_slot(&p, at, parts);
            }
            if crossing::crossing(line, parts).is_some() {
                return None;
            }
            // (put beside its joint, a wall off its plate may be over a slot as well)
            let own = own(&p, at, parts).map(|near| near[0].at.and_then(|at| off_a_slot(&near[0], at, parts)).unwrap_or(near));
            own.or_else(|| beside(&p, at, None, parts))
        }
        [a, b] if a.part != b.part => {
            let (at_a, at_b) = (a.at?, b.at?);
            let normal = |p: &Picked| parts[p.part].1.face_plane_normal(p.index).ok().flatten().map(|n| n.value);
            if dot(normal(&a)?, normal(&b)?).abs() <= FLAT_AGAINST || faces_meet((&a, at_a), (&b, at_b), parts).is_some() {
                return None;
            }
            beside(&a, at_a, Some(&b), parts).or_else(|| beside(&b, at_b, Some(&a), parts))
        }
        _ => None,
    }
}

/// Whether the face `p` clicked at `at` names its joint from there: with a part no further off its own than
/// joints are looked for (a part 10 mm away is not taken for the plate the face stands on, B3-14). A round
/// face is left to the builders that read it.
fn names_its_joint(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> bool {
    let body = parts[p.part].1;
    joint_face(p.part, p.index, at, parts)
        .is_some_and(|(_, other, _)| body.planar_face(p.index).is_none() || distance(body, other) <= DEFAULT_REACH_MM + 2.0 * OFF_JOINT)
        || bar_beside(p, at, parts).is_some()
}

/// The joint of the flat wall `p` clicked at `at` over a slot in the part it stands on, nearer the slot's floor or side
/// than the part's face beside it: the one its foot edge clicked there names, off the slot (W556, W653). `None` for a
/// click that names the joint it is at.
fn off_a_slot(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    let body = parts[p.part].1;
    body.planar_face(p.index)?;
    let (_, other, _) = joint_face(p.part, p.index, at, parts)?;
    let (under, floor, _) = face_at(parts, other).filter(|(under, ..)| *under != p.part)?;
    let joints = find_joints([body, parts[under].1], DEFAULT_REACH_MM).ok()?;
    let by_foot = |j: &&FoundJoint| {
        let straight = j.arc.is_none() && matches!(body.edge_curve_kind(j.edge.1), EdgeCurveKind::Line);
        j.kind == JointKind::InsideCorner && j.edge.0 == 0 && j.faces[1].face == p.index && straight
    };
    let feet: Vec<&FoundJoint> = joints.iter().filter(by_foot).collect();
    let off = |j: &FoundJoint| j.gap[0].abs().max(j.gap[1].abs());
    let nearer = |j: &FoundJoint| feet.iter().any(|k| k.edge == j.edge && off(k) + TOUCH < off(j));
    let far = |j: &FoundJoint| to_segment(at, j.path);
    let index = feet.iter().min_by(|x, y| far(x).total_cmp(&far(y)))?.edge.1;
    let ends = super::beside::straight(&body.edge_faces_and_points().get(index)?.1)?;
    let below = along(ends, at);
    // (the foot rests there, or the face named makes a corner of its own with the wall, a rib of that part)
    let rests = |j: &&FoundJoint| j.edge.1 == index && !nearer(j) && to_segment(below, j.path) <= off(j) + TOUCH;
    let named = |j: &FoundJoint| j.faces.iter().all(|f| f.face == if f.part == 0 { p.index } else { floor }) && !(j.edge.0 == 0 && nearer(j));
    if feet.iter().any(rests) || joints.iter().any(named) {
        return None;
    }
    let foot = Picked { part: p.part, index, at: Some(below), edge: true };
    let foot = super::edge_along::at_the_joint(foot, &[JointKind::InsideCorner], DEFAULT_REACH_MM, parts);
    let [on_wall, on_floor] = edge_as_faces(&foot, parts)?;
    let (seat, index, _) = face_at(parts, on_floor).filter(|(seat, ..)| *seat != p.part)?;
    face_at(parts, on_wall).filter(|&(part, wall, _)| (part, wall) == (p.part, p.index))?;
    Some([Picked { at: Some(on_wall), ..*p }, Picked { part: seat, index, at: Some(on_floor), edge: false }])
}

/// The joint face `p` itself makes with another part, the one nearest `at`: its two faces, `p` first.
pub(super) fn own(p: &Picked, at: [f64; 3], parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    nearest(p.part, &BTreeSet::from([p.index]), at, parts, |_, _| true).or_else(|| super::one_foot::under(p, at, parts))
}

/// The joint nearest `at` that a face beside `p` makes where its part stands on another: a face `p` runs
/// into round its bends first (the wall under a flange), then one across an edge (the side of a pad).
/// `on`: the face it has to stand on.
fn beside(p: &Picked, at: [f64; 3], on: Option<&Picked>, parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    let body = parts[p.part].1;
    let edges = body.edge_faces_and_points();
    // the faces across an edge from `f`, each with whether it looks the same way there
    let across = |f: usize| -> Vec<(usize, bool)> {
        let of = edges.iter().filter(|(faces, points)| faces.contains(&(f as u32)) && !points.is_empty());
        of.flat_map(|(faces, points)| {
            let q = points[points.len() / 2];
            let normal = |g: usize| body.face_normal_at(g, q).ok().flatten().map(arr);
            let mine = normal(f);
            faces
                .iter()
                .map(|&g| g as usize)
                .filter(|&g| g != f)
                .map(|g| (g, mine.zip(normal(g)).is_some_and(|(n, m)| dot(n, m) > SAME_WAY)))
                .collect::<Vec<_>>()
        })
        .collect()
    };
    let mut round = BTreeSet::from([p.index]);
    let mut ahead = vec![p.index];
    while let Some(f) = ahead.pop() {
        for (g, _) in across(f).into_iter().filter(|(_, smooth)| *smooth) {
            if round.insert(g) {
                ahead.push(g);
            }
        }
    }
    round.remove(&p.index);
    // (standing there by an edge of its own: a part standing on that face is another joint)
    let stands = |edge_part: usize, floor: (usize, usize)| edge_part == p.part && on.is_none_or(|on| (on.part, on.index) == floor);
    nearest(p.part, &round, at, parts, stands).or_else(|| {
        let sides: BTreeSet<usize> = across(p.index).into_iter().map(|(g, _)| g).filter(|g| !round.contains(g)).collect();
        nearest(p.part, &sides, at, parts, stands)
    })
}

/// The inside corner one of `faces` of part `part` makes with another part: one that touches before one
/// across a gap, then the nearest `at`. Its two faces, each picked just off the joint, `part`'s first.
/// `takes` is asked the part whose edge lies in the corner, and the other part and its face.
fn nearest(
    part: usize,
    faces: &BTreeSet<usize>,
    at: [f64; 3],
    parts: &[(&str, &Body)],
    takes: impl Fn(usize, (usize, usize)) -> bool,
) -> Option<[Picked; 2]> {
    if faces.is_empty() {
        return None;
    }
    let body = parts[part].1;
    let mut found: Vec<(usize, bool, f64, [Picked; 2])> = Vec::new();
    let mut others: Vec<usize> = (0..parts.len()).filter(|&o| o != part && !boxes_beyond(body, parts[o].1, DEFAULT_REACH_MM)).collect();
    // (the parts by the click first: a joint that touches there is nearer than any with a part farther off)
    others.sort_by_key(|&o| box_beyond(parts[o].1, at, NEIGHBOUR_REACH));
    for o in others {
        let other = parts[o].1;
        // (a joint with this part lies no farther than the reach from it)
        let touching = found.iter().filter(|(_, gapped, ..)| !gapped).map(|&(_, _, far, _)| far).reduce(f64::min);
        if touching.is_some_and(|far| box_beyond(other, at, far + DEFAULT_REACH_MM + TOUCH)) {
            continue;
        }
        for joint in find_joints([body, other], DEFAULT_REACH_MM).unwrap_or_default() {
            let [Some(mine), Some(theirs)] = [0, 1].map(|k| joint.faces.iter().find(|f| f.part == k).map(|f| f.face)) else { continue };
            let from = if joint.edge.0 == 0 { part } else { o };
            if joint.kind != JointKind::InsideCorner || joint.arc.is_some() || !faces.contains(&mine) || !takes(from, (o, theirs)) {
                continue;
            }
            let gap = joint.gap.into_iter().map(f64::abs).fold(0.0, f64::max);
            let q = along(joint.path, at);
            let reach = gap + 2.0 * OFF_JOINT;
            let Some((_, n)) = on_face(body, mine, q, reach) else { continue };
            let Some((_, m)) = on_face(other, theirs, q, reach) else { continue };
            // off the joint, up the one face and out over the other
            let Some((p, _)) = on_face(body, mine, vadd(q, vscale(m, OFF_JOINT)), reach) else { continue };
            let Some((r, _)) = on_face(other, theirs, vadd(q, vscale(n, OFF_JOINT)), reach) else { continue };
            let pair = [(part, mine, p), (o, theirs, r)].map(|(part, index, at)| Picked { part, index, at: Some(at), edge: false });
            found.push((o, gap > TOUCH, to_segment(at, joint.path), pair));
        }
        // a curved foot edge (a round post's, a web's on a shell), which that search does not read: one of this part's,
        // or of the part that stands on it (a branch on a pipe, #46197)
        for (from, to) in [(part, o), (o, part)] {
            let (standing, floor) = (parts[from].1, parts[to].1);
            for (index, (of, points)) in standing.edge_faces_and_points().iter().enumerate() {
                if points.len() < 3 || (from == part && !of.iter().any(|&f| faces.contains(&(f as usize)))) {
                    continue;
                }
                if points.iter().any(|&q| box_beyond(floor, arr(q), DEFAULT_REACH_MM)) {
                    continue;
                }
                let gap = floor.nearest_distances(points).into_iter().fold(0.0, f64::max);
                if gap > DEFAULT_REACH_MM {
                    continue;
                }
                let Some(near) = standing.closest_to_point(&[], &[index], at).ok().flatten() else { continue };
                let Some(ends) = edge_as_faces(&Picked { part: from, index, at: Some(near.to), edge: true }, parts) else { continue };
                let [p, r] = if from == part { ends } else { [ends[1], ends[0]] };
                let (Some((i, mine, _)), Some((k, theirs, _))) = (face_at(parts, p), face_at(parts, r)) else { continue };
                if i != part || k != o || !faces.contains(&mine) || !takes(from, (o, theirs)) {
                    continue;
                }
                let pair = [(part, mine, p), (o, theirs, r)].map(|(part, index, at)| Picked { part, index, at: Some(at), edge: false });
                found.push((o, gap > TOUCH, near.distance, pair));
            }
        }
    }
    // (of two as near, the one with the part listed first)
    found.sort_by_key(|(o, ..)| *o);
    found.into_iter().min_by(|x, y| x.1.cmp(&y.1).then(x.2.total_cmp(&y.2))).map(|(.., pair)| pair)
}

/// The point of the run `path` nearest `at`, clear of the run's ends (where other faces meet it).
pub(super) fn along([a, b]: [[f64; 3]; 2], at: [f64; 3]) -> [f64; 3] {
    let run = vsub(b, a);
    let length = dot(run, run).sqrt();
    if length <= TOUCH {
        return a;
    }
    let end = (2.0 * OFF_JOINT / length).min(0.5);
    vadd(a, vscale(run, (dot(vsub(at, a), run) / (length * length)).max(end).min(1.0 - end)))
}
