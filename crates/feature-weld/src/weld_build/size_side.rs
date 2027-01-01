//! The side of the standing part a fillet's size up to a pick is measured on
//! ([`size_up_to`](super::size_up_to), W477): the arrow side's corner, or the one behind the standing part.

use cad_geom::det::DetMath;
use solidcraft_kernel::Body;

use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Plane, Vec2};
use solidcraft_kernel::{FaceSurface, face_surface};

use super::{
    FilletPick, MARK_HEIGHT, NO_FAR_CORNER_PICK, Picked, Result, TOUCH, WeldBuildRefusal, arr, dot, edge_break, far_pick, fillet_joints, halves,
    in_order_of, joint_faces, joint_picks, lying_of, picked, run_into, smooth_run, to_segment,
};
use crate::up_to;
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{FilletFace, FilletSize};

/// A part and one of its faces.
type Face = (usize, usize);

/// The other side's own weld of a weld on both sides, alone and with its own picks, as it is built: its
/// size up to a pick is measured on it. `None` where the other side has no weld of its own.
pub fn other_side_alone(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    halves(s, parts).map(|(_, other)| other)
}

/// How many times a fillet's throat its equal legs are, in the corner of the first joint its picks name, on
/// the side the weld is on (the arrow side's, for a weld on both): 1 / cos(θ / 2) at the angle θ its faces
/// make, √2 where they are square; at a floating fillet's own angle. `None` for another weld, and where a
/// face is not flat (the angle changes along the joint).
pub fn fillet_leg_per_throat(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    leg_per_throat(s, parts, s.side == "other" && !s.both_sides)
}

/// [`fillet_leg_per_throat`] on the arrow side and on the other side of a weld on both sides: behind a
/// leaning part the corner is as wide as the one in front is narrow (W479). A weld of its own there is read
/// at its own joint. A weld on one side gives that side's twice.
pub fn fillet_legs_per_throat(s: &WeldSettings, parts: &[(&str, &Body)]) -> [Option<f64>; 2] {
    if !s.both_sides {
        return [fillet_leg_per_throat(s, parts); 2];
    }
    let other = match other_side_alone(s, parts) {
        Some(own) => fillet_leg_per_throat(&own, parts),
        None => leg_per_throat(s, parts, true),
    };
    [leg_per_throat(s, parts, false), other]
}

/// The most of [`fillet_leg_per_throat`] on the sides the weld is laid on.
pub(super) fn longest_leg_per_throat(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    if s.both_sides || s.all_around {
        return [false, true].into_iter().filter_map(|far| leg_per_throat(s, parts, far)).reduce(f64::max);
    }
    fillet_leg_per_throat(s, parts)
}

/// [`fillet_leg_per_throat`] in the corner picked, or with `far` in the one behind the standing part.
fn leg_per_throat(s: &WeldSettings, parts: &[(&str, &Body)], far: bool) -> Option<f64> {
    if s.weld_type != "fillet" {
        return None;
    }
    if s.path.is_some() {
        let half = (s.angle.unwrap_or(90.0).to_radians() / 2.0).det_cos();
        return (half > 1e-6).then(|| 1.0 / half);
    }
    if let Some(sharp) = edge_break::sharp(s, parts, far) {
        return leg_per_throat(&sharp.asked, &sharp.parts(parts), far);
    }
    let line = picked(s, "line", parts).ok()?;
    let near = *fillet_joints(&line, parts).0.first()?;
    let pick = if far { far_pick(&near, parts)? } else { near };
    let (_, on) = joint_faces(&pick, parts)?;
    if on.iter().any(|&(part, f, _)| parts[part].1.planar_face(f).is_none()) {
        return None;
    }
    // the outward normals open by 180° less θ
    let half = ((1.0 - dot(on[0].2, on[1].2)) / 2.0).max(0.0).sqrt();
    (half > 1e-6).then(|| 1.0 / half)
}

/// The joint's two faces on the side the size is measured on, in the order of `near`, the ones at the
/// joint picked in `line`: on the other side alone the ones behind the standing part. The same weld on
/// both sides is measured where `target` stands.
pub(super) fn faces(s: &WeldSettings, parts: &[(&str, &Body)], line: &[Picked], near: [Face; 2], target: &WeldPick) -> Result<[Face; 2]> {
    if s.both_sides {
        let stands_behind = |far: &[Face; 2]| target.point.or(target.edge).or(target.face).is_some_and(|p| behind(parts, near, *far, p));
        let far = if s.other_side.is_none() { far_faces(line, parts) } else { None };
        return Ok(far.filter(stands_behind).unwrap_or(near));
    }
    if s.side != "other" {
        return Ok(near);
    }
    far_faces(line, parts).ok_or(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK))
}

/// The place the size goes up to: where it was picked, else (an edge named by its part and index alone) the
/// middle of the edge.
pub(super) fn place(target: &WeldPick, parts: &[(&str, &Body)]) -> Option<[f64; 3]> {
    target.point.or(target.edge).or(target.face).or_else(|| {
        let (_, body) = parts.iter().find(|(name, _)| target.body.as_deref() == Some(*name))?;
        let (_, points) = body.edge_faces_and_points().into_iter().nth(target.index?)?;
        (!points.is_empty()).then(|| run_into::middle_of(&points.into_iter().map(arr).collect::<Vec<_>>()))
    })
}

/// The point of `face` nearest `q`.
fn nearest((part, face): Face, q: [f64; 3], parts: &[(&str, &Body)]) -> Option<[f64; 3]> {
    parts[part].1.closest_to_point(&[face], &[], q).ok().flatten().map(|c| c.to)
}

/// The place along the joint between `faces` that `q` lies off: on the edge the two make, the point nearest
/// `q`; where they make none (a root gap between them), a place on the second where they come together.
fn joint_place(parts: &[(&str, &Body)], faces: [Face; 2], q: [f64; 3]) -> Option<[f64; 3]> {
    // from one face to the other and back until it stands still: in their corner
    let mut p = q;
    for _ in 0..40 {
        let next = nearest(faces[1], nearest(faces[0], p, parts)?, parts)?;
        let still = to_segment(p, [next, next]) <= 1e-6;
        p = next;
        if still {
            break;
        }
    }
    let of_face = |(part, face): Face| {
        let edges = parts[part].1.edge_faces_and_points().into_iter().enumerate();
        edges.filter(move |(_, (on, _))| on.iter().any(|&f| f as usize == face)).map(move |(edge, _)| (part, edge))
    };
    let closest = |(part, edge): (usize, usize), p: [f64; 3]| parts[part].1.closest_to_point(&[], &[edge], p).ok().flatten();
    let along = faces.into_iter().flat_map(of_face).filter(|&edge| closest(edge, p).is_some_and(|c| c.distance <= TOUCH));
    // (an edge of one face alone, a wall's end, touches the joint too: only one lying on both all along is it)
    let held = |p: [f64; 3]| faces.iter().all(|&face| nearest(face, p, parts).is_some_and(|on| to_segment(p, [on, on]) <= TOUCH));
    let joint = along.filter_map(|edge| closest(edge, q)).filter(|c| held(c.to)).min_by(|a, b| a.distance.total_cmp(&b.distance));
    Some(joint.map_or(p, |c| c.to))
}

/// The planes the joint's two `faces` lie in; a curved one's is the plane it lies along at the place of the
/// joint that `q` lies off, where the leg up to `q` is (W864), on the faces the joint runs on to there (W970).
/// `None` where a face has none there.
pub(super) fn planes(parts: &[(&str, &Body)], faces: [Face; 2], q: Option<[f64; 3]>) -> Option<[up_to::Plane; 2]> {
    let flat = faces.map(|face| flat_plane(face, parts));
    if let [Some(a), Some(b)] = flat {
        return Some([a, b]);
    }
    let q = q?;
    if let Some(gauged) = beside_a_rod(parts, faces, q) {
        return Some(gauged);
    }
    let mut best = corner_beside(parts, faces, q)?;
    // on over the smooth edges of either part (an obround post's foot goes round four faces), as long as the two
    // stay as close as where they were picked: a rounded top rim is no foot
    let widest = best.apart + TOUCH;
    let (mut run, mut at) = (vec![faces], 0);
    while let Some(&pair) = run.get(at) {
        at += 1;
        for slot in 0..2 {
            let (part, face) = pair[slot];
            for next in smooth_run(parts[part].1, face, &[face]) {
                let mut on = pair;
                on[slot].1 = next;
                if run.contains(&on) {
                    continue;
                }
                let Some(corner) = corner_beside(parts, on, q).filter(|c| c.apart <= widest) else { continue };
                run.push(on);
                // (at the edge between two of them both are as near: the first stays)
                if corner.off < best.off - 1e-6 {
                    best = corner;
                }
            }
        }
    }
    Some(best.planes)
}

/// The corner two faces make at the place of their joint that a point lies off.
struct Corner {
    /// How far the point lies from that place.
    off: f64,
    /// How far apart the faces are there (a root gap; 0 where they touch).
    apart: f64,
    planes: [up_to::Plane; 2],
}

fn corner_beside(parts: &[(&str, &Body)], faces: [Face; 2], q: [f64; 3]) -> Option<Corner> {
    let at = joint_place(parts, faces, q)?;
    let [a, b] = faces.map(|face| plane_by(face, at, parts));
    let planes = [a?, b?];
    // (faces that only graze each other, under about 19 degrees: nothing to measure a leg from)
    up_to::leg_along(1.0, &planes[0], &planes[1]).filter(|leg| *leg < 3.0)?;
    let [a, b] = faces.map(|face| nearest(face, at, parts).map(|on| to_segment(at, [on, on])));
    Some(Corner { off: to_segment(q, [at, at]), apart: a?.max(b?), planes })
}

/// The planes a round bar's legs are read from where it only touches the flat face it lies on, as its bead is
/// built ([`lying_of`]): the flat face, and upright beside the bar where it is widest, on the side of `q`.
fn beside_a_rod(parts: &[(&str, &Body)], faces: [Face; 2], q: [f64; 3]) -> Option<[up_to::Plane; 2]> {
    let round = faces.iter().position(|&face| flat_plane(face, parts).is_none())?;
    let flat = flat_plane(faces[1 - round], parts)?;
    let (part, face) = faces[round];
    let FaceSurface::Cylinder { radius, .. } = face_surface(parts[part].1, face)? else { return None };
    let mut pair = [nearest(faces[round], q, parts)?; 2];
    pair[1 - round] = nearest(faces[1 - round], pair[round], parts)?;
    // (only the corner the legs start from is read, the same for any: as long as the bar's radius, or on a plate too
    // narrow for that the longest of its halves that fits, as the bead is laid there, W855, W958)
    let mut legs = std::iter::successors(Some(radius), |z| Some(0.5 * z)).take_while(|z| *z > MARK_HEIGHT);
    let run = legs.find_map(|z| lying_of(&FilletPick::Faces(pair), parts, FilletSize::Legs([z; 2]), (FilletFace::Flat, None)))?;
    if (run.wedge - std::f64::consts::FRAC_PI_2).abs() > 1e-9 {
        return None;
    }
    let upright = Plane::from_normal(run.frame.to_world(run.corner), run.frame.dir_to_world(Vec2::new(run.toe.signum(), 0.0)))?;
    let mut planes = [as_plane(&upright); 2];
    planes[1 - round] = flat;
    Some(planes)
}

fn as_plane(p: &Plane) -> up_to::Plane {
    [p.origin, p.x, p.y].map(arr)
}

fn flat_plane((part, face): Face, parts: &[(&str, &Body)]) -> Option<up_to::Plane> {
    parts[part].1.planar_face(face).map(|p| as_plane(&p))
}

/// The plane `face` lies in, a curved one's at its point nearest `q`.
fn plane_by(face: Face, q: [f64; 3], parts: &[(&str, &Body)]) -> Option<up_to::Plane> {
    flat_plane(face, parts).or_else(|| {
        let at = nearest(face, q, parts)?;
        let normal = parts[face.0].1.face_normal_at(face.1, at.into()).ok().flatten()?;
        Plane::from_normal(at.into(), normal).map(|p| as_plane(&p))
    })
}

/// Each joint `line` names as its two face picks, the nearest to `target` first, and whether z1 and z2 can be
/// told apart there; `None` for one joint picked by its edge or its two faces, read as it was picked (W864).
pub(super) fn joints_by(line: &[Picked], parts: &[(&str, &Body)], target: &WeldPick) -> Option<Vec<([Picked; 2], bool)>> {
    let joints = match line {
        [e] if e.edge || e.at.is_none() => return None,
        _ => fillet_joints(line, parts).0,
    };
    if joints.len() < 2 && line.len() == 2 && line.iter().all(|p| !p.edge && p.at.is_some()) {
        return None;
    }
    let first = joints.first().copied();
    let q = place(target, parts);
    let mut by: Vec<(f64, ([Picked; 2], bool))> = joints
        .into_iter()
        .filter_map(|mut pick| {
            if let Some(first) = &first {
                in_order_of(first, &mut pick, parts);
            }
            let on = joint_picks(&pick, parts)?;
            let off = q.and_then(|q| joint_place(parts, on.map(|p| (p.part, p.index)), q).map(|at| to_segment(q, [at, at])));
            Some((off.unwrap_or(f64::INFINITY), (on, matches!(pick, FilletPick::Faces(_)))))
        })
        .collect();
    by.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(by.into_iter().map(|(_, joint)| joint).collect())
}

/// Whether `p` lies in front of a face of the `far` corner and behind the one it stands for at the `near`.
fn behind(parts: &[(&str, &Body)], near: [Face; 2], far: [Face; 2], p: [f64; 3]) -> bool {
    let off = |face: Face| up_to::point_off_plane(&plane_by(face, p, parts)?, p);
    near.into_iter().zip(far).any(|(near, far)| near != far && off(near).is_none() && off(far).is_some_and(|d| d > TOUCH))
}

/// The two faces of the corner behind the standing part, where the other side's bead is laid.
fn far_faces(line: &[Picked], parts: &[(&str, &Body)]) -> Option<[Face; 2]> {
    let pick = match line {
        [a, b] => FilletPick::Faces([a.at?, b.at?]),
        _ => *fillet_joints(line, parts).0.first()?,
    };
    let (_, on) = joint_faces(&far_pick(&pick, parts)?, parts)?;
    Some(on.map(|(part, face, _)| (part, face)))
}
