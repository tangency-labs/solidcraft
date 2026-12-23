//! Whether a round or bevel has room along the seams a mutual trim makes by growing a surface at
//! more of its sides than the one nearest the other ([`crate::mutual_trim_to_blend`]).
//!
//! A surface grown at every short side has a seam with the other under each, and Surface Fillet
//! or Chamfer blends them all by one size. A size that fits the corner under the nearest side may
//! be too large for a sharper corner under another (a shelf in a lopsided channel). So before the
//! further sides are taken, each seam they make is measured: where the ball (or the bevel)
//! touches the two faces beside it, and whether those points lie on the faces, clear of the
//! faces' other edges and of the strips the other seams' blends take.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::distance::Members;
use crate::{ChamferSide, KernelError, Result, SeamSize};

/// Where along each seam edge the blend is measured, as fractions of the edge: its middle and
/// halfway from there to each end, since the angle between the faces may change along it.
const STATIONS: [f64; 3] = [0.25, 0.5, 0.75];

/// The most steps that bring a ball to touch both faces ([`ball`]). Each step solves the two
/// distances to first order, so the error squares at each: from a start read off the tangent
/// planes a ball that has a place settles in a handful.
const STEPS: usize = 32;

/// Where a blend touches one of the two faces beside a seam.
#[derive(Clone, Copy, Debug)]
enum Foot {
    /// At this point of the face, off its edges.
    On(Vec3),
    /// Past an edge of the face that does not run from the seam's end: the blend has no room.
    Off,
    /// Past a side of the face that runs from the seam's end, where a blend is cut off at its
    /// end: it says nothing of the room.
    PastTheEnd,
}

/// A blend's touch on `face` beside the seam, at the seam's point `at`.
#[derive(Clone, Copy, Debug)]
struct Touch {
    face: usize,
    at: Vec3,
    foot: Foot,
}

/// Why `regrown` (a surface grown at more sides than `one_side`, which was grown at the side
/// nearest the other alone) and `cut` (the other, cut by it) can't be sewn and blended by `size`
/// along the seams the further sides make; `None` where they can, or make no further seam. With
/// `ends`, a further seam that ends partway along an edge must also have an end a blend can be
/// given there ([`crate::seam_ends::seams_can_end`]).
///
/// # Errors
/// The stitch, the seams' reading, and an exact closest point or normal the kernel can't give.
pub(crate) fn no_room(one_side: &Body, regrown: &Body, cut: &Body, size: SeamSize, ends: bool) -> Result<Option<String>> {
    let sewn = crate::stitch(&[regrown, cut], 0.0)?;
    let seams = crate::sewn_seams(&sewn)?;
    let touch = sewn.size() * 1e-6 + 1e-9;
    let nearest: Vec<usize> = (0..one_side.face_count()).collect();
    let mut touches = Vec::with_capacity(seams.len());
    for seam in &seams {
        let off = crate::distance::edges_closest(&sewn, seam, one_side, Members::Faces(&nearest))?.ok_or_else(unmeasured)?.distance;
        touches.push((seam, off > touch, along(&sewn, seam, size, touch)?));
    }
    let what = match size {
        SeamSize::Round(_) => "round",
        SeamSize::Bevel { .. } => "chamfer",
    };
    for (seam, further, own) in &touches {
        if !further {
            continue;
        }
        let others: Vec<(&[usize], &[Touch])> =
            touches.iter().filter(|(s, _, _)| *s != *seam).map(|(s, _, o)| (s.as_slice(), o.as_slice())).collect();
        for t in own {
            let clear = match t.foot {
                Foot::PastTheEnd => true,
                Foot::Off => false,
                Foot::On(foot) => clear_of(&sewn, t.face, foot, &others, touch)?,
            };
            if !clear {
                return Ok(Some(format!("a {what} of this size has no room along the seam it would make there")));
            }
        }
    }
    if ends && touches.iter().any(|(_, further, _)| *further) && !crate::seam_ends::seams_can_end(&sewn)? {
        return Ok(Some(format!("the {what} can't end partway along the seam it would make there")));
    }
    Ok(None)
}

/// Whether `foot`, where a blend touches face `face`, is clear of the strips the blends of the
/// other seams (`others`, each its edges and its [`Touch`]es) take of the same face: farther from
/// each such seam than its own blend reaches back from it.
fn clear_of(sewn: &Body, face: usize, foot: Vec3, others: &[(&[usize], &[Touch])], touch: f64) -> Result<bool> {
    let beside = crate::surface_kind::face_edge_indices(sewn, face);
    for (seam, touches) in others {
        let back = touches.iter().filter(|t| t.face == face).filter_map(|t| if let Foot::On(p) = t.foot { Some(p.dist(t.at)) } else { None });
        let Some(back) = back.reduce(f64::max) else { continue };
        let edges: Vec<usize> = seam.iter().copied().filter(|e| beside.contains(e)).collect();
        if !edges.is_empty() && distance_to(foot, sewn, &edges)? <= back + touch {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where the blend of `size` along `seam` of `sewn` touches the faces beside it, at each of
/// [`STATIONS`] of each of its edges.
fn along(sewn: &Body, seam: &[usize], size: SeamSize, touch: f64) -> Result<Vec<Touch>> {
    let r = sewn.record();
    let mut touches = Vec::new();
    for &e in seam {
        let Some(edge) = r.edges.get(e) else { continue };
        let [u, v] = edge.uses.as_slice() else { continue };
        let faces = [u.face as usize, v.face as usize];
        let curve = ExactCurve::read(edge.parameters()).map_err(|_| unmeasured())?;
        // Which way along the cross product of the edge and a face's normal lies into the face:
        // the same all along the edge, read at its middle.
        let middle = curve.at(edge.interval, 0.5).ok_or_else(unmeasured)?;
        let mut into = [0.0; 2];
        for (way, face) in into.iter_mut().zip(faces) {
            let inward = Vec3::from(sewn.edge_inward(e, face)?);
            *way = if across(sewn, face, middle)?.dot(inward) < 0.0 { -1.0 } else { 1.0 };
        }
        for t in STATIONS {
            let station = curve.at(edge.interval, t).ok_or_else(unmeasured)?;
            let dirs = [across(sewn, faces[0], station)? * into[0], across(sewn, faces[1], station)? * into[1]];
            let tangent = station.1.normalized().ok_or_else(unmeasured)?;
            let feet = match size {
                SeamSize::Round(radius) => ball(sewn, faces, station.0, tangent, dirs, radius, touch)?,
                SeamSize::Bevel { distance, side, flip } => {
                    bevel(sewn, faces, station.0, dirs, setbacks(sewn, faces, station.0, dirs, distance, side, flip)?)?
                }
            };
            for (face, foot) in faces.into_iter().zip(feet) {
                let foot = match foot {
                    Some(p) => on_face(sewn, seam, e, face, p, touch)?,
                    None => Foot::Off,
                };
                touches.push(Touch { face, at: station.0, foot });
            }
        }
    }
    Ok(touches)
}

/// The unit direction square to an edge in `face`'s tangent plane at a point of the edge (with the
/// edge's derivative there), either way along it.
fn across(sewn: &Body, face: usize, (at, along): (Vec3, Vec3)) -> Result<Vec3> {
    let n = sewn.face_normal_at(face, at)?.ok_or_else(unmeasured)?;
    along.cross(n).normalized().ok_or_else(unmeasured)
}

/// Where a ball of `radius` rolling along the seam touches the two `faces` when its centre is in
/// the plane square to the seam at `at`: from the centre the faces' tangent planes give (`dirs`,
/// into each face), moved in that plane until its exact distances to both faces are the radius.
/// `None` for a face where no ball settles there.
fn ball(sewn: &Body, faces: [usize; 2], at: Vec3, tangent: Vec3, dirs: [Vec3; 2], radius: f64, touch: f64) -> Result<[Option<Vec3>; 2]> {
    let [d0, d1] = dirs;
    // The sine of half the angle between the faces, 0 where they fold onto each other.
    let half = (0.5 * (1.0 - d0.dot(d1))).max(0.0).sqrt();
    let Some(bisector) = (d0 + d1).normalized() else { return Ok([Some(at); 2]) };
    if half <= 1e-6 {
        return Ok([None; 2]);
    }
    let mut centre = at + bisector * (radius / half);
    for _ in 0..STEPS {
        let [p0, p1] = [closest(centre, sewn, faces[0])?, closest(centre, sewn, faces[1])?];
        let (short0, short1) = (radius - centre.dist(p0), radius - centre.dist(p1));
        if short0.abs() <= 0.1 * touch && short1.abs() <= 0.1 * touch {
            return Ok([Some(p0), Some(p1)]);
        }
        let square = |p: Vec3| (centre - p).normalized().map(|n| n - tangent * n.dot(tangent));
        let (Some(n0), Some(n1)) = (square(p0), square(p1)) else { return Ok([None; 2]) };
        let (a, b, c) = (n0.dot(n0), n0.dot(n1), n1.dot(n1));
        let det = a * c - b * b;
        if !(det > 1e-12) {
            return Ok([None; 2]);
        }
        centre = centre + n0 * ((short0 * c - short1 * b) / det) + n1 * ((short1 * a - short0 * b) / det);
    }
    Ok([None; 2])
}

/// Where a bevel set back `setbacks` from the seam touches the two `faces`, `dirs` into each from
/// `at`; `None` for a face it never meets.
fn bevel(sewn: &Body, faces: [usize; 2], at: Vec3, dirs: [Vec3; 2], setbacks: [Option<f64>; 2]) -> Result<[Option<Vec3>; 2]> {
    let mut feet = [None; 2];
    for ((foot, back), (face, dir)) in feet.iter_mut().zip(setbacks).zip(faces.into_iter().zip(dirs)) {
        if let Some(back) = back {
            *foot = Some(closest(at + dir * back, sewn, face)?);
        }
    }
    Ok(feet)
}

/// How far back a bevel stands from the seam on each of the two faces, as the chamfer reads its
/// sizes: `distance` on both, or on the reference face (the one whose normal there points most
/// upward, most downward with `flip`) with `side` for the other: a distance, or the angle the
/// bevel makes with the reference face. Where the normals point upward alike, either may be the
/// reference, so each face gets the larger. `None` where the bevel never meets the other face.
fn setbacks(
    sewn: &Body,
    faces: [usize; 2],
    at: Vec3,
    dirs: [Vec3; 2],
    distance: f64,
    side: Option<ChamferSide>,
    flip: bool,
) -> Result<[Option<f64>; 2]> {
    let other = match side {
        None => return Ok([Some(distance); 2]),
        Some(ChamferSide::Distance(d)) => Some(d),
        Some(ChamferSide::Angle(angle)) => {
            // The triangle of the two setbacks and the bevel, by the law of sines.
            let third = std::f64::consts::PI - angle - dirs[0].dot(dirs[1]).clamp(-1.0, 1.0).det_acos();
            (third > 1e-6).then(|| distance * angle.det_sin() / third.det_sin())
        }
    };
    let up = |face: usize| -> Result<f64> { Ok(sewn.face_normal_at(face, at)?.ok_or_else(unmeasured)?.z) };
    let first = (up(faces[0])? - up(faces[1])?) * if flip { -1.0 } else { 1.0 };
    Ok(if first > 1e-9 {
        [Some(distance), other]
    } else if first < -1e-9 {
        [other, Some(distance)]
    } else {
        [other.map(|d| d.max(distance)); 2]
    })
}

/// How `foot`, a point of `face` a blend of `seam` touches it at beside its edge `e`, lies on the
/// face ([`Foot`]): the face is trimmed, so a blend that would touch its surface past an edge has
/// its closest point on that edge.
fn on_face(sewn: &Body, seam: &[usize], e: usize, face: usize, foot: Vec3, touch: f64) -> Result<Foot> {
    let r = sewn.record();
    let ends = r.edges.get(e).map(|x| x.vertices).unwrap_or_default();
    let (mut sides, mut others) = (Vec::new(), Vec::new());
    for k in crate::surface_kind::face_edge_indices(sewn, face) {
        let Some(edge) = r.edges.get(k) else { continue };
        // A closed face's own seam is no edge of the face.
        if matches!(edge.uses.as_slice(), [u, v] if u.face == v.face) {
            continue;
        }
        if k != e && edge.vertices.iter().any(|v| ends.contains(v)) {
            sides.push(k);
        } else if k == e || !seam.contains(&k) {
            others.push(k);
        }
    }
    if !sides.is_empty() && distance_to(foot, sewn, &sides)? <= touch {
        return Ok(Foot::PastTheEnd);
    }
    Ok(if !others.is_empty() && distance_to(foot, sewn, &others)? <= touch { Foot::Off } else { Foot::On(foot) })
}

/// The exact closest point of face `face` of `body`, as trimmed, to `p`.
fn closest(p: Vec3, body: &Body, face: usize) -> Result<Vec3> {
    Ok(crate::distance::point_closest(p, body, Members::Faces(&[face]))?.ok_or_else(unmeasured)?.to)
}

/// The exact distance from `p` to the edges `edges` of `body`.
fn distance_to(p: Vec3, body: &Body, edges: &[usize]) -> Result<f64> {
    Ok(crate::distance::point_closest(p, body, Members::Edges(edges))?.ok_or_else(unmeasured)?.distance)
}

fn unmeasured() -> KernelError {
    KernelError::Failed("the room for a blend along a seam can't be measured".into())
}
