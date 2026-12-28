//! A fillet from one face clicked away from its joint (W371): high up a web, on the top of a plate lying
//! on another, on a flange bent off the wall that stands there. The click is taken as the two faces of the
//! joint nearest it, each clicked beside that joint, so everything asked of the weld reads it as it reads
//! two faces picked there.

use std::collections::BTreeSet;

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::{
    OFF_JOINT, Picked, TOUCH, arr, bar_beside, boxes_beyond, crossing, distance, dot, edge_as_faces, face_at, faces_meet, find_joints, joint_face,
    kept, let_in, on_face, to_segment, vadd, vscale, vsub,
};
use crate::weld_joints::{DEFAULT_REACH_MM, JointKind};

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
        || let_in::by_rims(&line, parts).or_else(|| moved(&line, parts).map(Vec::from)).unwrap_or_else(|| line.clone()),
    )
}

fn moved(line: &[Picked], parts: &[(&str, &Body)]) -> Option<[Picked; 2]> {
    match *line {
        [p] => {
            let at = p.at?;
            if names_its_joint(&p, at, parts) || crossing::crossing(line, parts).is_some() {
                return None;
            }
            own(&p, at, parts).or_else(|| beside(&p, at, None, parts))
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
    let edges = body.edge_faces_and_points();
    let mut found: Vec<(bool, f64, [Picked; 2])> = Vec::new();
    for o in (0..parts.len()).filter(|&o| o != part && !boxes_beyond(body, parts[o].1, DEFAULT_REACH_MM)) {
        let other = parts[o].1;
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
            found.push((gap > TOUCH, to_segment(at, joint.path), pair));
        }
        // a curved foot edge (a round post's, a web's on a shell), which that search does not read
        for (index, (of, points)) in edges.iter().enumerate() {
            if points.len() < 3 || !of.iter().any(|&f| faces.contains(&(f as usize))) {
                continue;
            }
            let gap = other.nearest_distances(points).into_iter().fold(0.0, f64::max);
            if gap > DEFAULT_REACH_MM {
                continue;
            }
            let far = |v: &Vec3| to_segment(at, [arr(*v); 2]);
            let Some(q) = points.iter().min_by(|x, y| far(x).total_cmp(&far(y))) else { continue };
            let Some([p, r]) = edge_as_faces(&Picked { part, index, at: Some(arr(*q)), edge: true }, parts) else { continue };
            let (Some((i, mine, _)), Some((k, theirs, _))) = (face_at(parts, p), face_at(parts, r)) else { continue };
            if i != part || k != o || !faces.contains(&mine) || !takes(part, (o, theirs)) {
                continue;
            }
            let pair = [(part, mine, p), (o, theirs, r)].map(|(part, index, at)| Picked { part, index, at: Some(at), edge: false });
            found.push((gap > TOUCH, far(q), pair));
        }
    }
    found.into_iter().min_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1))).map(|(.., pair)| pair)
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
