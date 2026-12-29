//! The corner behind a fillet's joint ([`super::far_pick`]) where a line square through the standing
//! part does not lead to it: a ring round a tube or a rod, whose other side is the tube's other rim or,
//! where the part goes through the plate, the plate's far face; a wall coped onto a round part; faces
//! clicked away from a curved joint; a rim flush with the other part's.

use solidcraft_kernel::Body;

use super::contact::contact_edges;
use super::{
    FilletPick, NEIGHBOUR_REACH, OFF_JOINT, Picked, Ring, TOUCH, arr, box_beyond, corner_behind, dot, edge_as_faces, edges_close, face_at, far_pick,
    joint_faces, joint_picks, on_face, ring_joint, to_segment, vadd, vscale, vsub, vunit,
};

type P3 = [f64; 3];
/// The part, the face and its normal at each of a joint's two points.
type On = [(usize, usize, P3); 2];

/// How far up a wall on a round part the line through it is tried again (mm): near the joint it leaves
/// through the wall's own coped foot, or a hole's wall.
const HIGHER: [f64; 4] = [1.0, 2.0, 4.0, 8.0];

/// The joint on the other side of `ring`, which `pair` on the faces `on` names: a tube's other rim on the
/// same face, else round the same part on the plate's far face, else, for a pipe that ends inside the
/// plate's bore, its end there, else the corner behind a pipe that overhangs a narrower flange. `None` round
/// a solid bar standing on the plate.
pub(super) fn ring_behind(ring: &Ring, pair: [P3; 2], on: On, parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    let flat = usize::from(parts[on[0].0].1.planar_face(on[0].1).is_none());
    let round = 1 - flat;
    let from = vsub(pair[round], ring.centre);
    let radial = vunit(vsub(from, vscale(ring.n, dot(from, ring.n))))?;
    let root = vadd(ring.centre, vscale(radial, ring.radius));
    // (close to the joint: the faces may be clicked anywhere, each on its own side of the part)
    let mut near = pair;
    near[round] = vadd(root, vscale(ring.n, OFF_JOINT));
    near[flat] = vadd(root, vscale(radial, ring.out * OFF_JOINT));
    let at = face_at(parts, near[0]).zip(face_at(parts, near[1])).map(|(a, b)| [a, b]);
    // (through a solid bar the line comes out at the same ring again)
    let another = |far: &[P3; 2]| {
        let there = face_at(parts, far[0]).zip(face_at(parts, far[1])).and_then(|(a, b)| ring_joint(*far, [a, b], parts));
        there.is_some_and(|r| (r.radius - ring.radius).abs() > TOUCH || dot(r.n, ring.n) < 0.0)
    };
    let behind = |at: On, wall: usize| corner_behind(near, at, wall, vscale(at[wall].2, -1.0), parts).filter(another);
    let ended = |at: On| {
        let body = parts[at[round].0].1;
        body.edge_faces_and_points().iter().filter(|(faces, _)| faces.contains(&(at[round].1 as u32))).find_map(|(_, points)| {
            let deep = dot(vsub(arr(*points.first()?), ring.centre), ring.n);
            let end = vadd(root, vscale(ring.n, deep));
            let mut far = near;
            far[round] = vsub(end, vscale(radial, OFF_JOINT));
            far[flat] = vsub(end, vscale(ring.n, OFF_JOINT));
            (deep < -TOUCH).then_some(far).filter(another)
        })
    };
    let bare = || {
        on.iter().find_map(|&(part, face, _)| {
            parts[part].1.edge_faces_and_points().iter().filter(|(faces, _)| faces.contains(&(face as u32))).find_map(|(_, points)| {
                let q = arr(*points.first()?);
                if dot(vsub(q, ring.centre), ring.n).abs() > TOUCH { None } else { behind_a_bare_edge(q, parts).filter(another) }
            })
        })
    };
    at.and_then(|at| behind(at, round).or_else(|| behind(at, flat)).or_else(|| if ring.out > 0.0 { ended(at) } else { None })).or_else(bare)
}

/// [`corner_behind`] from higher up the wall ([`HIGHER`]), where the other part is round.
pub(super) fn from_higher(pair: [P3; 2], on: On, wall: usize, parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    let ((part, face, n), (base, seat, m)) = (on[wall], on[1 - wall]);
    if parts[base].1.planar_face(seat).is_some() {
        return None;
    }
    let up = vunit(vsub(m, vscale(n, dot(m, n))))?;
    HIGHER.into_iter().find_map(|h| {
        let (p, n) = on_face(parts[part].1, face, vadd(pair[wall], vscale(up, h)), h)?;
        let (mut higher, mut at) = (pair, on);
        higher[wall] = p;
        at[wall].2 = n;
        corner_behind(higher, at, wall, vscale(n, -1.0), parts)
    })
}

/// The points naming the joint between two faces `on`, one of them curved, beside an edge they meet at:
/// the faces may be clicked far from it, where no line through a part leads to a corner.
pub(super) fn at_the_joint(on: On, parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    if on.iter().all(|&(part, face, _)| parts[part].1.planar_face(face).is_some()) {
        return None;
    }
    [(on[0], on[1]), (on[1], on[0])].into_iter().find_map(|((part, wall, _), (other, seat, _))| {
        let lies = |p: &solidcraft_kernel::api::Vec3| parts[other].1.point_lies_on_face(seat, *p, TOUCH).ok().flatten().is_some();
        parts[part].1.edge_faces_and_points().iter().enumerate().find_map(|(index, (faces, points))| {
            let at = arr(*points.get(points.len() / 2)?);
            let meets = points.len() > 1 && faces.contains(&(wall as u32)) && points.iter().all(lies);
            if meets { edge_as_faces(&Picked { part, index, at: Some(at), edge: true }, parts) } else { None }
        })
    })
}

/// The corner behind a round wall whose rim is clicked where the other part ends flush with it or short of it: of the two
/// points `pair` naming that joint the one beside the rim lies in the air, on none of the faces `on` (W673).
/// shortcut: round walls; upgrade when the other side of a flat wall flush with its plate's edge is asked for by that edge.
pub(super) fn past_the_rim(pair: [P3; 2], on: [Option<(usize, usize, P3)>; 2], parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    let ((part, wall, n), beside) = match on {
        [Some(wall), None] => (wall, pair[1]),
        [None, Some(wall)] => (wall, pair[0]),
        _ => return None,
    };
    if parts[part].1.planar_face(wall).is_some() {
        return None;
    }
    behind_a_bare_edge(vsub(beside, vscale(n, OFF_JOINT)), parts)
}

/// The corner behind a wall whose foot edge, picked at `q`, has none of its own: flush with the other
/// part's rim, or past it (a flange no wider than its pipe).
pub(super) fn behind_a_bare_edge(q: P3, parts: &[(&str, &Body)]) -> Option<[P3; 2]> {
    let around = |of: usize, reach: f64| parts.iter().enumerate().filter(move |&(i, (_, body))| i != of && !box_beyond(body, q, reach));
    around(usize::MAX, TOUCH).find_map(|(part, (_, body))| {
        // (finer than the reach below, which a point right on a round edge must keep)
        let lines = body.edge_polylines(TOUCH / 10.0).ok()?;
        let off = |edge: usize| -> f64 {
            let steps = lines.get(edge).into_iter().flat_map(|points| points.windows(2));
            steps.map(|w| to_segment(q, [arr(w[0]), arr(w[1])])).fold(f64::INFINITY, f64::min)
        };
        let edges = body.edge_faces_and_points();
        // (the seam up a round wall ends on its rim, and lies as near where that is clicked at the seam. Only an
        // edge `q` lies on: a click up a wall, level with the top of a box behind it, took the wall's foot for it)
        let between = edges.iter().enumerate().filter(|(_, (faces, _))| faces.len() == 2).map(|(edge, (faces, _))| (off(edge), faces));
        let (_, faces) = between.filter(|(away, _)| *away <= TOUCH).min_by(|a, b| a.0.total_cmp(&b.0))?;
        let &[f, g] = faces.as_slice() else { return None };
        [(f as usize, g as usize), (g as usize, f as usize)].into_iter().find_map(|(wall, foot)| {
            // the way up off the foot, and a point up the wall
            let m = vscale(body.face_plane_normal(foot).ok().flatten()?.value, -1.0);
            let (_, n) = on_face(body, wall, q, TOUCH)?;
            let up = vunit(vsub(m, vscale(n, dot(m, n))))?;
            let (from, n) = on_face(body, wall, vadd(q, vscale(up, OFF_JOINT)), 2.0 * OFF_JOINT)?;
            around(part, NEIGHBOUR_REACH).find_map(|(other, (_, under))| {
                // each flat face the foot lies on
                (0..under.face_count()).find_map(|seat| {
                    let up = under.face_plane_normal(seat).ok().flatten()?.value;
                    let level = dot(vsub(arr(under.planar_face(seat)?.origin), q), m);
                    if dot(up, m) < 1.0 - 1e-6 || level.abs() > TOUCH {
                        return None;
                    }
                    corner_behind([from, q], [(part, wall, n), (other, seat, m)], 0, vscale(n, -1.0), parts)
                })
            })
        })
    })
}

/// Whether the corners behind `joints`, each beside a curved face, run closed on edges of their own: a
/// nozzle's joint on the inside of its vessel, or the bore of a tube coped onto another. Not a web's or a
/// solid bar's, whose corner behind lies on the loop round it.
pub(super) fn runs_closed_behind(joints: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    let run = |pick: &FilletPick| -> Option<Vec<(usize, usize)>> {
        let edges = contact_edges(&joint_picks(pick, parts)?, parts, true, true)?;
        let closed = edges.chunk_by(|a, b| a.part == b.part).all(|of| edges_close(parts[of[0].part].1, of.iter().map(|e| e.edge)));
        (closed && !edges.is_empty()).then(|| edges.iter().map(|e| (e.part, e.edge)).collect())
    };
    let curved = |pick: &FilletPick| {
        joint_faces(pick, parts).is_some_and(|(_, on)| on.iter().any(|&(part, face, _)| parts[part].1.planar_face(face).is_none()))
    };
    joints.iter().all(|pick| {
        curved(pick)
            && run(pick).zip(far_pick(pick, parts).and_then(|far| run(&far))).is_some_and(|(own, far)| far.iter().all(|edge| !own.contains(edge)))
    })
}

/// Whether the corner behind each of `joints` is one of them too: both rims of a tube picked.
pub(super) fn both_picked(joints: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    let key = |pick: &FilletPick| {
        joint_faces(pick, parts).map(|(_, on)| {
            let mut key = [(on[0].0, on[0].1), (on[1].0, on[1].1)];
            key.sort_unstable();
            key
        })
    };
    let named: Vec<[(usize, usize); 2]> = joints.iter().filter_map(&key).collect();
    joints.iter().all(|pick| far_pick(pick, parts).and_then(|far| key(&far)).is_some_and(|far| named.contains(&far)))
}
