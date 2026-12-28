//! All around a foot whose edges do not close a loop the weld can run along (#24180, B14-8): an
//! opening crosses it (a mouse hole in a web, a drain hole in a box section, a slot), or a side has no
//! corner for a fillet (flush with the other part's edge, or past it). One bead along the sides that
//! are left, the corners between them wrapped; it stops at the opening and at the bare side.

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::{FilletPick, OFF_JOINT, TOUCH, around_foot, distance_within, dot, joint_faces, on_face, side_joint, vadd, vscale, vsub, vunit};

type P3 = [f64; 3];

/// Two ends of a foot's edges this near are one (mm, squared).
const SAME: f64 = 1e-6;

/// The places along a foot's edge its joint is looked for, after its middle (over a hole in the plate).
pub(super) const PLACES: [f64; 6] = [0.25, 0.75, 0.125, 0.875, 0.375, 0.625];

/// An edge of a face of a part lying face down on a floor: that foot, the side face that rises from the
/// edge, its ends, its middle, its points.
pub(super) type LevelEdge = (u32, usize, [P3; 2], P3, Vec<P3>);

fn near(a: P3, b: P3) -> bool {
    dot(vsub(a, b), vsub(a, b)) < SAME
}

/// Flat face `foot` of `body`, whose edges and their faces are `edges`, and the faces that go on from it
/// in its plane: a bent sheet's end is a face for each leg and each bend (B3-1).
pub(super) fn in_one_plane(body: &Body, edges: &[(Vec<u32>, Vec<Vec3>)], foot: u32) -> Vec<u32> {
    let normal = |f: u32| body.face_plane_normal(f as usize).ok().flatten().map(|n| n.value);
    let mut faces = vec![foot];
    let Some(m) = normal(foot) else { return faces };
    let mut i = 0;
    while let Some(&f) = faces.get(i) {
        for &g in edges.iter().filter(|(fs, _)| fs.contains(&f)).flat_map(|(fs, _)| fs) {
            if !faces.contains(&g) && normal(g).is_some_and(|n| dot(n, m) > 1.0 - 1e-9) {
                faces.push(g);
            }
        }
        i += 1;
    }
    faces
}

/// Every edge of the feet of `body` on the floor through `floor` of normal `m`; faces that make one
/// foot ([`in_one_plane`]) go by the first of them.
pub(super) fn level_edges(body: &Body, m: P3, floor: P3) -> Vec<LevelEdge> {
    let down = |f: u32| body.face_plane_normal(f as usize).ok().flatten().is_some_and(|n| dot(n.value, m) < -0.999);
    let edges = body.edge_faces_and_points();
    let mut feet: Vec<Vec<u32>> = Vec::new();
    edges
        .iter()
        .filter(|(fs, pts)| fs.len() == 2 && pts.len() >= 2 && pts.iter().all(|p| dot(vsub([p.x, p.y, p.z], floor), m).abs() <= TOUCH))
        .filter_map(|(fs, pts)| {
            let foot = *fs.iter().find(|&&f| down(f))?;
            let g = *fs.iter().find(|&&f| f != foot && !down(f))?;
            let pts: Vec<P3> = pts.iter().map(|v| [v.x, v.y, v.z]).collect();
            let ends = [*pts.first()?, *pts.last()?];
            let mid = if pts.len() == 2 { vscale(vadd(ends[0], ends[1]), 0.5) } else { *pts.get(pts.len() / 2)? };
            let one = feet.iter().find(|one| one.contains(&foot)).cloned().unwrap_or_else(|| {
                let one = in_one_plane(body, &edges, foot);
                feet.push(one.clone());
                one
            });
            Some((*one.first()?, g as usize, ends, mid, pts))
        })
        .collect()
}

/// Whether the straight edge `edge` of `body`, on a flat foot, is the wall of an opening through a rounded side
/// of it (a cable hole in a tube, B35-10): the part goes on over the opening there, and at the other end of the
/// rounded side too. A wall with nothing over it, the end of a half shell, is a side of the foot.
pub(super) fn opens_round_side(body: &Body, edge: usize) -> bool {
    let edges = body.edge_faces_and_points();
    let ends = |e: usize| edges.get(e).and_then(|(_, pts)| Some([*pts.first()?, *pts.last()?].map(|p| [p.x, p.y, p.z])));
    let straight = |e: usize| edges.get(e).is_some_and(|(_, pts)| pts.len() == 2);
    let on = |e: usize, foot: u32| edges.get(e).is_some_and(|(fs, _)| fs.contains(&foot));
    let covered = |e: usize, foot: u32, down: P3| {
        let wall = edges.get(e).and_then(|(fs, _)| fs.iter().copied().find(|&f| f != foot));
        let (Some(wall), Some([a, b])) = (wall, ends(e)) else { return false };
        let mid = vscale(vadd(a, b), 0.5);
        let Some((_, n)) = on_face(body, wall as usize, mid, TOUCH) else { return false };
        let Some(off) = vunit(vsub(n, vscale(down, dot(n, down)))) else { return false };
        let from = vadd(mid, vscale(vsub(off, down), TOUCH));
        body.face_hits_by_ray(from, vscale(down, -1.0)).is_ok_and(|hits| !hits.is_empty())
    };
    let (true, Some(own), Some((feet, _))) = (straight(edge), ends(edge), edges.get(edge)) else { return false };
    feet.iter().any(|&foot| {
        let Some(down) = body.face_plane_normal(foot as usize).ok().flatten().map(|n| n.value) else { return false };
        // where the rounded sides that start at this wall end (one may be stored in several arcs)
        let arcs: Vec<[P3; 2]> = (0..edges.len()).filter(|&k| !straight(k) && on(k, foot)).filter_map(&ends).collect();
        let mut far = own.to_vec();
        let mut i = 0;
        while let Some(&p) = far.get(i) {
            for &[a, b] in &arcs {
                let next = if near(a, p) {
                    b
                } else if near(b, p) {
                    a
                } else {
                    continue;
                };
                if !far.iter().any(|&q| near(q, next)) {
                    far.push(next);
                }
            }
            i += 1;
        }
        let opening = |q: P3| {
            (0..edges.len())
                .any(|k| k != edge && straight(k) && on(k, foot) && ends(k).is_some_and(|e| e.iter().any(|&p| near(p, q))) && covered(k, foot, down))
        };
        covered(edge, foot, down) && far.into_iter().skip(2).any(opening)
    })
}

/// Whether edge `k` of a foot's `edges` (each its side face and its ends) is the wall of an opening
/// through a side of the foot: it runs into the part from where an edge of that side stops, and the side
/// has another edge further on in line, past the opening it stands over.
/// shortcut: openings in straight sides; upgrade when one in a rounded side or on a corner is asked for.
pub(super) fn crosses(body: &Body, edges: &[(usize, [P3; 2])], k: usize) -> bool {
    let Some(&(wall, [start, end])) = edges.get(k) else { return false };
    [(start, end), (end, start)].into_iter().any(|(p, inner)| {
        edges.iter().filter(|(side, _)| *side != wall).any(|&(side, [a, b])| {
            let far = match (near(a, p), near(b, p)) {
                (true, false) => b,
                (false, true) => a,
                _ => return false,
            };
            let Some(way) = vunit(vsub(p, far)) else { return false };
            let on = |q: P3| {
                let t = dot(vsub(q, p), way);
                t * t > SAME && t > 0.0 && near(q, vadd(p, vscale(way, t)))
            };
            // (round a rib on that side the foot runs out from it and back: no opening)
            edges.iter().any(|&(other, [c, d])| other == side && on(c) && on(d))
                && on_face(body, side, p, TOUCH).is_some_and(|(_, n)| dot(vsub(inner, p), n) < 0.0)
        })
    })
}

/// The joints all around a foot.
pub(super) struct Round {
    /// One for each of its sides, or for each side left.
    pub(super) picks: Vec<FilletPick>,
    /// Where the weld cannot close round it, how many of its sides have no corner or no room for one.
    pub(super) bare: Option<usize>,
    /// Of those, the ones with no room at a corner alone: each may have a bead of its own.
    pub(super) short: Vec<FilletPick>,
}

/// The joints all around the foot at joint `pick`, for legs of `reach`. `None` where the joint has no foot,
/// or no two of its sides left meet at a corner (a bead a side, laid by the caller).
pub(super) fn round(pick: &FilletPick, parts: &[(&str, &Body)], reach: f64) -> Option<Round> {
    let closed = around_foot(pick, parts);
    left(pick, parts, reach, closed.is_some()).or_else(|| closed.map(|picks| Round { picks, bare: None, short: Vec::new() }))
}

/// The joint at the side of part `part` rising from `edge` of its foot, on a floor of normal `m`: looked for
/// at its middle, then along it (over a hole in the floor, or where the side runs off it).
pub(super) fn joint_at(parts: &[(&str, &Body)], part: usize, edge: &LevelEdge, m: P3) -> Option<FilletPick> {
    let (_, side, [a, b], mid, pts) = edge;
    let place = |t: f64| if pts.len() == 2 { vadd(*a, vscale(vsub(*b, *a), t)) } else { pts[(t * (pts.len() - 1) as f64) as usize] };
    std::iter::once(*mid).chain(PLACES.map(place)).find_map(|p| side_joint(parts, part, *side, p, m))
}

/// Which of the sides `taken` of a foot of part `part` have no room for a leg at one of their corners, though
/// the foot stands on its floor all round: the floor's edge runs past at a slant, or is notched there. The
/// kernel's ring takes the size that fits its narrowest corner, a tenth of a millimetre there. A floor's edge
/// nearer than `OFF_JOINT` counts as flush, as it does all along a side ([`side_joint`]); the next side
/// goes with it where the slant cuts off the end of its bead.
fn short(parts: &[(&str, &Body)], part: usize, edges: &[LevelEdge], taken: &[usize], m: P3, leg: f64) -> Vec<usize> {
    let off_floor = |p: P3| !parts.iter().enumerate().any(|(i, (_, other))| i != part && distance_within(other, p, TOUCH) <= TOUCH);
    // (a rounded side has its corners on it: they are the kernel's)
    let out = |k: usize| {
        let (_, side, _, mid, pts) = &edges[k];
        let (_, n) = on_face(parts[part].1, *side, *mid, TOUCH).filter(|_| pts.len() == 2)?;
        vunit(vsub(n, vscale(m, dot(n, m))))
    };
    let outs: Vec<(usize, P3)> = taken.iter().filter_map(|&k| Some((k, out(k)?))).collect();
    // no floor `by` out from side `k` at its end `c`, `inward` along it from there
    let bare = |&(k, out): &(usize, P3), c: P3, by: f64, inward: f64| {
        let half = vsub(edges[k].3, c);
        let share = (inward / dot(half, half).sqrt().max(SAME)).min(1.0);
        off_floor(vadd(vadd(c, vscale(half, share)), vscale(out, by)))
    };
    let mut found = Vec::new();
    for side in &outs {
        for c in edges[side.0].2 {
            if !bare(side, c, OFF_JOINT, 0.0) {
                continue;
            }
            let next = outs.iter().find(|next| next.0 != side.0 && edges[next.0].2.iter().any(|&p| near(p, c)));
            // (the floor's edge crosses the other side of the corner: that bead ends there, as past any edge)
            // (a corner on the floor whose two sides are alike, the floor clipped evenly there: one gives way,
            // or each would leave it to the other)
            let gives_way = |next: &(usize, P3)| {
                let (own, other) = (bare(side, c, leg, leg), bare(next, c, leg, leg));
                if own == other && !off_floor(c) { side.0 > next.0 } else { other || !own }
            };
            if next.is_some_and(|next| bare(next, c, OFF_JOINT, 0.0) && gives_way(next)) {
                continue;
            }
            found.push(side.0);
            found.extend(next.filter(|next| bare(next, c, leg, 0.0)).map(|next| next.0));
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The joints of the sides left of a foot that is not closed. `closes`: its edges close a loop, each with a
/// joint. `None` for such a foot with no opening and room at every corner, and where another foot of the
/// part ends within `reach` of this one (walls apart at a notched corner under one lid, WS6).
fn left(pick: &FilletPick, parts: &[(&str, &Body)], reach: f64, closes: bool) -> Option<Round> {
    let (pair, on) = joint_faces(pick, parts)?;
    for wall in [0, 1] {
        let ((part, side, _), m) = (on[wall], on[1 - wall].2);
        let body = parts[part].1;
        let edges = level_edges(body, m, pair[1 - wall]);
        let Some(start) = edges.iter().position(|e| e.1 == side) else { continue };
        let lines: Vec<(usize, [P3; 2])> = edges.iter().map(|e| (e.1, e.2)).collect();
        let opening: Vec<bool> = (0..edges.len()).map(|k| crosses(body, &lines, k)).collect();
        if opening[start] {
            return None;
        }
        let ends_near = |j: usize, k: usize, by: f64| edges[j].2.iter().any(|&p| edges[k].2.iter().any(|&q| dot(vsub(p, q), vsub(p, q)) <= by * by));
        let meet = |j: usize, k: usize| edges[j].0 == edges[k].0 && ends_near(j, k, SAME.sqrt());
        // on from the picked side, round its corners and along the same side past an opening: what
        // lies behind an opening (a box section's bore) is not reached
        let mut taken = vec![start];
        let mut i = 0;
        while let Some(&k) = taken.get(i) {
            for j in 0..edges.len() {
                if !opening[j] && !taken.contains(&j) && (edges[j].1 == edges[k].1 || meet(j, k)) {
                    taken.push(j);
                }
            }
            i += 1;
        }
        let short = if closes { short(parts, part, &edges, &taken, m, reach) } else { Vec::new() };
        if closes && short.is_empty() && !(0..edges.len()).any(|j| opening[j] && taken.iter().any(|&k| meet(j, k))) {
            return None;
        }
        let other_foot = |j: usize| !taken.iter().any(|&k| edges[k].0 == edges[j].0);
        if (0..edges.len()).any(|j| other_foot(j) && taken.iter().any(|&k| ends_near(j, k, reach))) {
            return None;
        }
        let joint = |k: usize| joint_at(parts, part, &edges[k], m);
        let joints: Vec<(usize, Option<FilletPick>)> = taken.iter().map(|&k| (k, joint(k).filter(|_| !short.contains(&k)))).collect();
        let laid: Vec<usize> = joints.iter().filter(|(_, joint)| joint.is_some()).map(|(k, _)| *k).collect();
        if !laid.iter().any(|&j| laid.iter().any(|&k| j != k && edges[j].1 != edges[k].1 && meet(j, k))) {
            return None;
        }
        // (a side in two stretches is one joint: the bead runs along both)
        let faces = |joint: &FilletPick| joint_faces(joint, parts).map(|(_, on)| on.map(|(part, face, _)| (part, face)));
        let (mut picks, mut named, mut bare): (Vec<FilletPick>, Vec<_>, Vec<usize>) = (Vec::new(), Vec::new(), Vec::new());
        for (k, joint) in joints {
            match joint {
                Some(joint) if !named.contains(&faces(&joint)) => {
                    named.push(faces(&joint));
                    picks.push(joint);
                }
                Some(_) => {}
                None if bare.contains(&edges[k].1) => {}
                None => bare.push(edges[k].1),
            }
        }
        let short = short.into_iter().filter_map(joint).collect();
        return Some(Round { picks, bare: Some(bare.len()), short });
    }
    None
}
