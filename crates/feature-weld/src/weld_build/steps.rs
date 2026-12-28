//! All around a part standing on feet at several heights, a step between them (B15-8: a web notched over
//! two plates; B45-13: over a step milled in one): the foot picked was welded alone, the others left bare
//! and not named.

use solidcraft_kernel::Body;

use super::beside::SAME_WAY;
use super::edge_break::seated;
use super::{FilletPick, OFF_JOINT, TOUCH, dot, fillet_joints, in_order_of, joint_faces, picked, side_joint, vadd, vscale, vsub};
use crate::weld::WeldSettings;

/// An edge of a foot or of the step between two, under a side of the part.
struct Side {
    face: usize,
    ends: [[f64; 3]; 2],
    middle: [f64; 3],
    /// Up off what the foot, or the step, lies against.
    up: [f64; 3],
}

/// The joints of fillet `s` all around such a part, up its steps as well, each named like the first one
/// picked, and how many of its sides stand flush with the other part's edge and have none. `None` for a
/// part on one level, for the inside asked for, and where a pick names another joint.
pub(super) fn around(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Vec<FilletPick>, usize)> {
    if s.both_sides || s.side == "other" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let picks = fillet_joints(&line, parts).0;
    let first = picks.first()?;
    let (pair, on) = joint_faces(first, parts)?;
    let sides = |wall: usize| sides(parts, on[wall].0, on[wall].1, (on[1 - wall].2, pair[1 - wall])).map(|found| (on[wall].0, found));
    let (part, sides) = sides(0).or_else(|| sides(1))?;
    let mut joints: Vec<FilletPick> = sides.iter().filter_map(|e| side_joint(parts, part, e.face, e.middle, e.up)).collect();
    let flush = sides.len() - joints.len();
    let key = |pick: &FilletPick| {
        let mut key = joint_faces(pick, parts)?.1.map(|(part, face, _)| (part, face));
        key.sort_unstable();
        Some(key)
    };
    let keys: Vec<_> = joints.iter().map(key).collect();
    if !picks.iter().all(|pick| key(pick).is_some_and(|k| keys.contains(&Some(k)))) {
        return None;
    }
    joints.iter_mut().for_each(|joint| in_order_of(first, joint, parts));
    Some((joints, flush))
}

/// The sides of `part`'s feet and of the steps between them, from the joint of its face `side` with the
/// `floor`: that one's normal, and a point on it. `None` where no step leads from that foot to another.
fn sides(parts: &[(&str, &Body)], part: usize, side: usize, (m, floor): ([f64; 3], [f64; 3])) -> Option<Vec<Side>> {
    let body = parts[part].1;
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let edges: Vec<([usize; 2], Vec<[f64; 3]>)> = body
        .edge_faces_and_points()
        .into_iter()
        .filter_map(|(faces, points)| match faces[..] {
            [f, g] if points.len() >= 2 => Some(([f as usize, g as usize], points.into_iter().map(super::arr).collect())),
            _ => None,
        })
        .collect();
    let down: Vec<usize> = (0..body.face_count()).filter(|&f| normal(f).is_some_and(|n| dot(n, m) < -SAME_WAY)).collect();
    let beside = |f: usize, g: usize| edges.iter().any(|(on, _)| on.contains(&f) && on.contains(&g));
    let height = |f: usize| body.planar_face(f).map(|p| dot(vsub([p.origin.x, p.origin.y, p.origin.z], floor), m));
    let level = |f: usize, g: usize| height(f).zip(height(g)).is_some_and(|(a, b)| (a - b).abs() <= TOUCH);
    let start = down.iter().copied().find(|&f| beside(f, side) && height(f).is_some_and(|h| h.abs() <= TOUCH))?;
    // whether face `f` lies wholly on one side of the plane of `step`, and `g` on the other
    let splits = |step: usize, f: usize, g: usize| {
        let (Some(n), Some(plane)) = (normal(step), body.planar_face(step)) else { return false };
        let o = [plane.origin.x, plane.origin.y, plane.origin.z];
        let reach = |f: usize| {
            let far = edges.iter().filter(|(on, _)| on.contains(&f)).flat_map(|(_, points)| points).map(|p| dot(vsub(*p, o), n));
            far.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], d| [lo.min(d), hi.max(d)])
        };
        let ([a, b], [c, d]) = (reach(f), reach(g));
        (b <= TOUCH && c >= -TOUCH) || (d <= TOUCH && a >= -TOUCH)
    };
    let (mut feet, mut steps) = (vec![start], Vec::new());
    let mut i = 0;
    while let Some(&f) = feet.get(i) {
        for step in (0..body.face_count()).filter(|&r| !down.contains(&r) && beside(r, f)) {
            for &g in down.iter().filter(|&&g| beside(step, g) && !level(f, g) && splits(step, f, g)) {
                if !feet.contains(&g) {
                    feet.push(g);
                    steps.push(step);
                }
            }
        }
        i += 1;
    }
    if steps.is_empty() {
        return None;
    }
    let ours = |f: &usize| feet.contains(f) || steps.contains(f);
    let all: Vec<Side> = edges
        .iter()
        .filter_map(|(on, points)| {
            let (foot, face) = match on {
                [f, g] if ours(f) && !ours(g) => (*f, *g),
                [g, f] if ours(f) && !ours(g) => (*f, *g),
                _ => return None,
            };
            let ends = [*points.first()?, *points.last()?];
            let middle = if points.len() == 2 { vscale(vadd(ends[0], ends[1]), 0.5) } else { *points.get(points.len() / 2)? };
            let n = normal(foot)?;
            // (the two feet of one level run on into each other; a foot in the air is no foot)
            (!down.contains(&face) && seated(parts, part, middle, n)).then_some(Side { face, ends, middle, up: vscale(n, -1.0) })
        })
        .collect();
    // the picked side and the ones that meet it end to end; of the rest (a web between two walls) those
    // that look into the open, not a hollow's inside
    let mut taken: Vec<usize> = vec![all.iter().position(|e| e.face == side)?];
    let mut i = 0;
    while let Some(&k) = taken.get(i) {
        let near = |a: &[f64; 3], b: &[f64; 3]| dot(vsub(*a, *b), vsub(*a, *b)) <= TOUCH * TOUCH;
        for (j, e) in all.iter().enumerate() {
            if !taken.contains(&j) && e.ends.iter().any(|a| all[k].ends.iter().any(|b| near(a, b))) {
                taken.push(j);
            }
        }
        i += 1;
    }
    let open = |e: &Side| {
        let Some((_, n)) = super::on_face(body, e.face, e.middle, TOUCH) else { return false };
        let from = vadd(vadd(e.middle, vscale(e.up, OFF_JOINT)), vscale(n, OFF_JOINT));
        body.face_hits_by_ray(from, n).is_ok_and(|hits| hits.is_empty())
    };
    Some(all.into_iter().enumerate().filter(|(j, e)| taken.contains(j) || open(e)).map(|(_, e)| e).collect())
}
