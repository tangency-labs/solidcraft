//! A joint's picked faces cut in pieces since they were picked (a groove across the plate, a split face):
//! each piece is a joint of its own with the other face (B28-2, B28-6). And a face picked under the part
//! that stands on it, whose point alone reads as that part's (B38-1).

use std::collections::BTreeMap;

use solidcraft_kernel::Body;

use super::{OFF_JOINT, Picked, TOUCH, box_beyond, dot, face_at, find_joints, names_joint, on_face, vadd, vscale, vsub, vunit};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind};

/// Which of `faces` are pieces of one flat face of their part: another of them lies on its plane.
pub(super) fn split(faces: &[(&Picked, [f64; 3])], parts: &[(&str, &Body)]) -> Vec<bool> {
    // (each two faces asked once: a weld over 32 joints picks one plate face 32 times)
    let mut asked: BTreeMap<[usize; 3], bool> = BTreeMap::new();
    let mut flush = |a: &Picked, b: &Picked| {
        a.part == b.part
            && a.index != b.index
            && *asked
                .entry([a.part, a.index.min(b.index), a.index.max(b.index)])
                .or_insert_with(|| parts[a.part].1.faces_flush_with(a.index, &[b.index]).is_ok_and(|on| !on.is_empty()))
    };
    faces.iter().map(|(a, _)| faces.iter().any(|(b, _)| flush(a, b))).collect()
}

/// The two points naming the corner in which the picked faces `a` and `b` of two parts touch along some of
/// an edge: a web's foot runs on past a piece of the plate under it.
pub(super) fn meet(a: &Picked, b: &Picked, parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    beside_joint(a, b, parts, TOUCH)
}

/// [`meet`] for two faces that each run on past the other along their corner: a box's side and the lower end wall lapped
/// over its end, a floor and a wall that hangs down beside it, shorter (W740). `None` where a third part lies against either there.
pub(super) fn lap(a: &Picked, b: &Picked, parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    let covers = |body: &Body, q: [f64; 3]| !box_beyond(body, q, TOUCH) && matches!(body.face_within(q.into(), TOUCH), Ok(Some(_)));
    let covered = |q: [f64; 3]| parts.iter().enumerate().any(|(k, (_, body))| k != a.part && k != b.part && covers(body, q));
    meet(a, b, parts).filter(|pair| !pair.iter().any(|&q| covered(q)))
}

/// `pair`, the points `a` and `b` were picked at, moved beside the joint of the two where another part's
/// face lies over one of them, so it reads as that face.
pub(super) fn clear(a: &Picked, b: &Picked, parts: &[(&str, &Body)], pair: [[f64; 3]; 2]) -> [[f64; 3]; 2] {
    let reads = |q: [f64; 3], p: &Picked| face_at(parts, q).is_none_or(|(part, face, _)| (part, face) == (p.part, p.index));
    if a.part == b.part || (reads(pair[0], a) && reads(pair[1], b)) {
        return pair;
    }
    beside_joint(a, b, parts, DEFAULT_REACH_MM).unwrap_or(pair)
}

/// A point on each of the flat faces `a` and `b`, a little off the longest straight inside corner they
/// make no more than `reach` apart, where no other part covers them.
fn beside_joint(a: &Picked, b: &Picked, parts: &[(&str, &Body)], reach: f64) -> Option<[[f64; 3]; 2]> {
    let bodies = [parts[a.part].1, parts[b.part].1];
    let mut joints = find_joints(bodies, DEFAULT_REACH_MM).ok()?;
    joints.retain(|j| {
        j.kind == JointKind::InsideCorner && j.arc.is_none() && j.gap.iter().all(|g| g.abs() <= reach) && names_joint(j, &[*a, *b], a.part)
    });
    let long = |j: &FoundJoint| {
        let d = vsub(j.path[1], j.path[0]);
        dot(d, d)
    };
    joints.sort_by(|x, y| long(y).total_cmp(&long(x)));
    joints.iter().find_map(|joint| {
        let [on, rising] = joint.faces;
        let normal = |part: usize, face: usize| bodies[part].face_plane_normal(face).ok().flatten().map(|n| n.value);
        let (n, r) = (normal(on.part, on.face)?, normal(rising.part, rising.face)?);
        // on each face, square to the joint, away from the other
        let (out, up) = (vunit(vsub(r, vscale(n, dot(r, n))))?, vunit(vsub(n, vscale(r, dot(r, n))))?);
        let middle = vscale(vadd(joint.path[0], joint.path[1]), 0.5);
        let near = OFF_JOINT + joint.gap[0].abs().max(joint.gap[1].abs());
        let mut points = [[0.0; 3]; 2];
        for (f, way) in [(on, out), (rising, up)] {
            let (q, _) = on_face(bodies[f.part], f.face, vadd(middle, vscale(way, OFF_JOINT)), near)?;
            points[f.part] = q;
        }
        let reads = |q: [f64; 3], p: &Picked| face_at(parts, q).is_some_and(|(part, face, _)| (part, face) == (p.part, p.index));
        (reads(points[0], a) && reads(points[1], b)).then_some(points)
    })
}
