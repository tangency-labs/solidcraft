//! Whether a round or bevel has room along the seams a mutual trim makes by growing a surface at
//! more of its sides than the one nearest the other ([`crate::mutual_trim_to_blend`]).
//!
//! A surface grown at every short side has a seam with the other under each, and Surface Fillet
//! or Chamfer blends them all by one size. A size that fits the corner under the nearest side may
//! be too large for a sharper corner under another (a shelf in a lopsided channel). So before the
//! further sides are taken, each seam is measured: where the ball (or the bevel)
//! touches the two faces beside it, and whether those points lie on the faces, clear of the
//! faces' other edges and of the strips the other seams' blends take. The points picked on the
//! surfaces must stay clear of the strips too: the blended surfaces are told apart by them.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::seam_ends::faces_running_on;
use solidcore_record::Vec3;
use solidcore_record::brep::Loop;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::distance::Members;
use crate::{ChamferSide, KernelError, Result, SeamSize, SeamsToBlend};

/// Where along each seam edge the blend is measured, as fractions of the edge: its middle and
/// halfway from there to each end, since the angle between the faces may change along it. Its two
/// ends are measured as well ([`SeamEdge::stations`]).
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
    /// Past a side of the face that runs from the seam edge's end, where a blend is cut off at its
    /// end: alone it says nothing of the room ([`along`]).
    PastTheEnd,
}

/// A blend's touch on `face` beside the seam, at the seam's point `at`.
#[derive(Clone, Copy, Debug)]
struct Touch {
    face: usize,
    at: Vec3,
    foot: Foot,
}

/// The blend a mutual trim's seams are to take, and the points picked on the two surfaces.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PickedBlend<'a> {
    pub(crate) by: SeamsToBlend,
    pub(crate) picks: &'a [Vec3],
}

/// Why `regrown` (a surface grown at more sides than `one_side`, which was grown at the side
/// nearest the other alone) and `cut` (the other, cut by it) can't be sewn and take `blend` along
/// every seam; `None` where they can, or where the further sides make no further seam. The seam
/// under the nearest side is measured too: where the blend has no room there, one of both seams
/// is refused, though that seam's alone may roll on over the next face. With `ends`, a seam may
/// end partway along an edge, where the blend must have an end it can be given and the room it
/// needs on what is kept along the seams to give it ([`crate::seam_ends::ready_to_blend`]). Nor may
/// a blend cover a point picked on the surfaces ([`covered`]): such a result is refused once it is
/// blended ([`crate::check_round_picks`]), though the nearest side's alone may leave the point clear.
/// Nor may a face beside a seam have a hole in it ([`has_a_hole`]), which no blend is made on yet.
///
/// # Errors
/// The stitch, the seams' reading, and an exact closest point or normal the kernel can't give.
pub(crate) fn no_room(one_side: &Body, regrown: &Body, cut: &Body, blend: PickedBlend<'_>) -> Result<Option<String>> {
    let PickedBlend { by: blend, picks } = blend;
    let sewn = crate::stitch(&[regrown, cut], 0.0)?;
    let seams = crate::sewn_seams(&sewn)?;
    let touch = sewn.size() * 1e-6 + 1e-9;
    let nearest: Vec<usize> = (0..one_side.face_count()).collect();
    let mut further = false;
    for seam in &seams {
        let off = crate::distance::edges_closest(&sewn, seam, one_side, Members::Faces(&nearest))?.ok_or_else(unmeasured)?.distance;
        further = further || off > touch;
    }
    if !further {
        return Ok(None);
    }
    let what = match blend.size {
        SeamSize::Round(_) => "round",
        SeamSize::Bevel { .. } => "chamfer",
    };
    let crowded = || Some(format!("grown there too, it has a seam where a {what} of this size has no room"));
    if !has_room(&sewn, &seams, blend.size, touch)? {
        return Ok(crowded());
    }
    if let Some(pick) = covered(&sewn, &seams, picks, blend.size, touch)? {
        let at = crate::surface_trim::point_words(pick);
        return Ok(Some(format!(
            "grown there too, a {what} of this size would cover the point picked at {at} (pick a point clear of the {what}s to extend this side too)"
        )));
    }
    let holed = || Some(format!("grown there too, it has a seam beside a face with a hole in it, where no {what} of a surface can be made yet"));
    if !blend.ends {
        return Ok(if has_a_hole(&sewn, &seams) { holed() } else { None });
    }
    let Some((kept, kept_seams)) = crate::seam_ends::ready_to_blend(&sewn)? else {
        return Ok(Some(format!("grown there too, it has a seam the {what} can't end partway along")));
    };
    if has_a_hole(&kept, &kept_seams) {
        return Ok(holed());
    }
    // Where seams' ends are set apart, a face may have been split between two seams: each blend
    // must lie on its own seam's piece.
    if kept.face_count() != sewn.face_count() || kept_seams != seams {
        return Ok(if has_room(&kept, &kept_seams, blend.size, touch)? { None } else { crowded() });
    }
    Ok(None)
}

/// Whether a blend of `size` along each of `seams` of `body` lies on the faces beside it, clear of
/// their other edges and of the strips the other seams' blends take.
fn has_room(body: &Body, seams: &[Vec<usize>], size: SeamSize, touch: f64) -> Result<bool> {
    let mut touches = Vec::with_capacity(seams.len());
    for seam in seams {
        touches.push((seam.as_slice(), along(body, seam, size, touch)?));
    }
    for (k, (_, own)) in touches.iter().enumerate() {
        let others: Vec<(&[usize], &[Touch])> = touches.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, (s, t))| (*s, t.as_slice())).collect();
        for t in own {
            let clear = match t.foot {
                Foot::PastTheEnd => true,
                Foot::Off => false,
                Foot::On(foot) => clear_of(body, t.face, foot, &others, touch)?,
            };
            if !clear {
                return Ok(false);
            }
        }
    }
    Ok(true)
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

/// Whether a face beside one of `seams` has a hole in it: a loop after its first, the outline, that
/// no seam runs along. The fillet executive asks of each edge round it which side its material is
/// on, to keep what stands there, and refuses the edges of a surface body, which bound none.
fn has_a_hole(body: &Body, seams: &[Vec<usize>]) -> bool {
    let r = body.record();
    let on_seam = |e: usize| seams.iter().any(|seam| seam.contains(&e));
    let beside: std::collections::BTreeSet<u32> =
        seams.iter().flatten().filter_map(|&e| r.edges.get(e)).flat_map(|x| x.uses.iter().map(|u| u.face)).collect();
    beside.into_iter().filter_map(|f| r.faces.get(f as usize)).any(|face| {
        face.loops.iter().skip(1).any(|l| matches!(l, Loop::Edges { edges } if !edges.is_empty() && !edges.iter().any(|u| on_seam(u.edge as usize))))
    })
}

/// The first of `picks` that a blend of `size` along one of `seams` covers ([`covers`]).
fn covered(sewn: &Body, seams: &[Vec<usize>], picks: &[Vec3], size: SeamSize, touch: f64) -> Result<Option<Vec3>> {
    let running_on = faces_running_on(sewn.record(), &seams.iter().flatten().copied().collect());
    for &pick in picks {
        let face = crate::surfaces::picked_face(sewn, pick)?;
        let on = closest(pick, sewn, face)?;
        let beside = crate::surface_kind::face_edge_indices(sewn, face);
        for seam in seams {
            // Every edge of the seam, not the nearest alone: where the strips differ, a wide one
            // reaches past a corner of the seam to points nearer the edge of a narrow one.
            let own: Vec<usize> = seam.iter().copied().filter(|e| beside.contains(e)).collect();
            for &e in &own {
                // Where the face's edge goes straight on past the seam's end, the blend ends square to
                // the seam there. It runs out to a side that leans back.
                if running_on.iter().any(|x| x.straight && x.face == face && x.edge == e && x.square.height(on) < -touch) {
                    continue;
                }
                if !covers(sewn, e, face, pick, on, size, touch)? {
                    continue;
                }
                let round_the_corner = match past_a_corner(sewn, &own, e, face, on, touch)? {
                    Some(next) => covers(sewn, next, face, pick, on, size, touch)?,
                    None => true,
                };
                if round_the_corner {
                    return Ok(Some(pick));
                }
            }
        }
    }
    Ok(None)
}

/// Whether the blend of `size` along seam edge `e` covers `pick`, whose nearest point `on` is on
/// `face` beside it: read in the plane square to the edge at its point nearest `on`, where `on` lies
/// no farther from the edge than the blend touches the face, or `pick`, off the face, comes nearer
/// a bevel than the face. (A ball touches the face, so a point nearer the ball's near side than
/// the face lies over the strip.) It does too where no ball settles there.
fn covers(sewn: &Body, e: usize, face: usize, pick: Vec3, on: Vec3, size: SeamSize, touch: f64) -> Result<bool> {
    let Some(edge) = SeamEdge::read(sewn, e)? else { return Ok(false) };
    let [a, b] = edge.interval;
    let fraction = match crate::surfaces::nearest_parameter(&edge.curve, edge.interval, on) {
        Some((t, _)) => ((t - a) / (b - a)).clamp(0.0, 1.0),
        // At one of its ends.
        None => {
            let away = |t: f64| edge.curve.point(t).map(|p| p.dist(on)).ok_or_else(unmeasured);
            if away(a)? <= away(b)? { 0.0 } else { 1.0 }
        }
    };
    let there = edge.touched(sewn, fraction, size, touch)?;
    let Some(((_, into), foot)) = edge.faces.into_iter().zip(there.dirs).zip(there.feet).find(|((f, _), _)| *f == face) else { return Ok(false) };
    let Some(foot) = foot else { return Ok(true) };
    let square = |p: Vec3| {
        let d = p - there.at;
        d - there.tangent * d.dot(there.tangent)
    };
    let back = square(on);
    if back.dot(into) >= -touch && back.len() <= square(foot).len() + touch {
        return Ok(true);
    }
    Ok(match (size, there.feet) {
        (SeamSize::Bevel { .. }, [Some(p), Some(q)]) => off_segment(square(pick), square(p), square(q)) <= pick.dist(on) + touch,
        _ => false,
    })
}

/// The distance from `p` to the segment from `a` to `b`.
fn off_segment(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let along = b - a;
    let long = along.dot(along);
    let t = if long > 0.0 { ((p - a).dot(along) / long).clamp(0.0, 1.0) } else { 0.0 };
    p.dist(a + along * t)
}

/// Where `on`, a point of `face`, lies past an end of seam edge `e` from which another of the seam's
/// edges beside the face (`own`) goes on, and the face's corner there is a half turn or more, that
/// other edge: round such a corner a blend covers only what both edges' strips do, while in a
/// corner of less than a half turn each strip runs on to the other's.
fn past_a_corner(sewn: &Body, own: &[usize], e: usize, face: usize, on: Vec3, touch: f64) -> Result<Option<usize>> {
    let r = sewn.record();
    let (Some(edge), Some(ends)) = (SeamEdge::read(sewn, e)?, r.edges.get(e).map(|x| x.vertices)) else { return Ok(None) };
    for (v, far) in ends.into_iter().zip([false, true]) {
        let (end, leaving) = edge.leaving(far)?;
        if (on - end).dot(leaving) >= -touch {
            continue;
        }
        let Some(into) = edge.inward(sewn, face, (end, leaving), far)? else { continue };
        for &next in own.iter().filter(|g| **g != e) {
            let Some(from) = r.edges.get(next).map(|x| x.vertices).filter(|x| x.contains(&v)) else { continue };
            let Some(on_from) = SeamEdge::read(sewn, next)? else { continue };
            if into.dot(on_from.leaving(from[0] != v)?.1) <= 1e-6 {
                return Ok(Some(next));
            }
        }
    }
    Ok(None)
}

/// A seam edge read for where a blend along it touches the two faces beside it.
struct SeamEdge {
    faces: [usize; 2],
    curve: ExactCurve,
    interval: [f64; 2],
    /// The point and derivative at its middle.
    middle: (Vec3, Vec3),
    /// Which way along the cross product of the edge and each face's normal lies into the face:
    /// the same all along the edge, read at its middle.
    into: [f64; 2],
}

/// Where a blend touches the faces beside a [`SeamEdge`] at one of its points.
struct Touched {
    faces: [usize; 2],
    at: Vec3,
    tangent: Vec3,
    /// The direction into each face, square to the edge.
    dirs: [Vec3; 2],
    /// The point of each face, as trimmed; `None` where the blend has none.
    feet: [Option<Vec3>; 2],
}

impl Touched {
    /// Where a ball touches `face` were both faces flat: r/tan(φ/2) into it from the edge, φ the angle
    /// between them. `None` for a bevel, and where they fold onto each other.
    fn by_planes(&self, face: usize, size: SeamSize) -> Option<Vec3> {
        let SeamSize::Round(radius) = size else { return None };
        let [d0, d1] = self.dirs;
        let cos = d0.dot(d1);
        let into = self.faces.into_iter().zip(self.dirs).find(|(f, _)| *f == face)?.1;
        (cos < 1.0 - 1e-12).then(|| self.at + into * (radius * ((1.0 + cos).max(0.0) / (1.0 - cos)).sqrt()))
    }
}

impl SeamEdge {
    /// Edge `e` of `sewn`; `None` for one that isn't between two faces.
    fn read(sewn: &Body, e: usize) -> Result<Option<Self>> {
        let Some(edge) = sewn.record().edges.get(e) else { return Ok(None) };
        let [u, v] = edge.uses.as_slice() else { return Ok(None) };
        let faces = [u.face as usize, v.face as usize];
        let curve = ExactCurve::read(edge.parameters()).map_err(|_| unmeasured())?;
        let middle = curve.at(edge.interval, 0.5).ok_or_else(unmeasured)?;
        let mut into = [0.0; 2];
        for (way, face) in into.iter_mut().zip(faces) {
            let inward = Vec3::from(sewn.edge_inward(e, face)?);
            *way = if across(sewn, face, middle)?.dot(inward) < 0.0 { -1.0 } else { 1.0 };
        }
        Ok(Some(SeamEdge { faces, curve, interval: edge.interval, middle, into }))
    }

    /// [`STATIONS`] and one just inside each end (`true`), where a face beside a tapered corner may be
    /// shorter than at them all: twenty touch distances in, so that a foot there is told apart from
    /// one on the side at the end ([`on_face`]).
    fn stations(&self, touch: f64) -> impl Iterator<Item = (f64, bool)> + use<> {
        let long = self.middle.1.len();
        let near = if long > 80.0 * touch { 20.0 * touch / long } else { 0.25 };
        STATIONS.into_iter().map(|t| (t, false)).chain([(near, true), (1.0 - near, true)])
    }

    /// The edge's end (its second with `far`) and the unit direction in which it leaves it.
    fn leaving(&self, far: bool) -> Result<(Vec3, Vec3)> {
        let (end, d) = self.curve.at(self.interval, if far { 1.0 } else { 0.0 }).ok_or_else(unmeasured)?;
        let along = d.normalized().ok_or_else(unmeasured)?;
        Ok((end, if far { along * -1.0 } else { along }))
    }

    /// The direction into `face` at the end [`SeamEdge::leaving`] gave; `None` for a face not beside it.
    fn inward(&self, sewn: &Body, face: usize, (end, leaving): (Vec3, Vec3), far: bool) -> Result<Option<Vec3>> {
        let Some((_, into)) = self.faces.into_iter().zip(self.into).find(|(f, _)| *f == face) else { return Ok(None) };
        let along = if far { leaving * -1.0 } else { leaving };
        Ok(Some(across(sewn, face, (end, along))? * into))
    }

    /// Where the blend of `size` touches the faces at `fraction` of the edge.
    fn touched(&self, sewn: &Body, fraction: f64, size: SeamSize, touch: f64) -> Result<Touched> {
        let (faces, into) = (self.faces, self.into);
        let station = self.curve.at(self.interval, fraction).ok_or_else(unmeasured)?;
        let dirs = [across(sewn, faces[0], station)? * into[0], across(sewn, faces[1], station)? * into[1]];
        let tangent = station.1.normalized().ok_or_else(unmeasured)?;
        let feet = match size {
            SeamSize::Round(radius) => ball(sewn, faces, station.0, tangent, dirs, radius, touch)?,
            SeamSize::Bevel { distance, side, flip } => {
                bevel(sewn, faces, station.0, dirs, setbacks(sewn, faces, station.0, dirs, distance, side, flip)?)?
            }
        };
        Ok(Touched { faces, at: station.0, tangent, dirs, feet })
    }
}

/// Where the blend of `size` along `seam` of `sewn` touches the faces beside it, at each of
/// [`SeamEdge::stations`] of each of its edges. A face it touches at none of them, past its sides at every
/// one (a face that narrows away from the seam), has no room for it.
fn along(sewn: &Body, seam: &[usize], size: SeamSize, touch: f64) -> Result<Vec<Touch>> {
    let mut touches = Vec::new();
    for &e in seam {
        let Some(edge) = SeamEdge::read(sewn, e)? else { continue };
        let faces = edge.faces;
        let mut here = Vec::new();
        for (t, at_end) in edge.stations(touch) {
            let there = edge.touched(sewn, t, size, touch)?;
            for (face, foot) in faces.into_iter().zip(there.feet) {
                let foot = match foot {
                    Some(p) => on_face(sewn, seam, e, face, p, touch)?,
                    // Beside a side that leans in over the seam no ball may settle at its very end:
                    // the tangent planes say where it would touch.
                    None => match there.by_planes(face, size).filter(|_| at_end) {
                        Some(p) => on_face(sewn, seam, e, face, closest(p, sewn, face)?, touch)?,
                        None => Foot::Off,
                    },
                };
                here.push(Touch { face, at: there.at, foot });
            }
        }
        let on = |face: usize| here.iter().any(|t| t.face == face && matches!(t.foot, Foot::On(_)));
        let missed: Vec<Touch> = faces.into_iter().filter(|f| !on(*f)).map(|face| Touch { face, at: edge.middle.0, foot: Foot::Off }).collect();
        touches.extend(here);
        touches.extend(missed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ShortSides, extrude_sheet, patch_region, stitch};
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

    /// A shelf z = −1 from x = −3/2 to `right`, y 2…8.
    fn shelf(right: f64) -> Body {
        let plane = Plane::new(Vec3::new(0.0, 0.0, -1.0), Vec3::X, Vec3::Y).unwrap();
        let outer = Loop2::polygon(&[(-1.5, 2.0), (right, 2.0), (right, 8.0), (-1.5, 8.0)].map(|(x, y)| Vec2::new(x, y)));
        patch_region(&plane, &Region2 { outer, holes: vec![] }).unwrap()
    }

    /// The V below it: a left leg (−3/2, −1) to (0, −5), y 2…`end`, and a right one on to (10, −1),
    /// y 2…8. The corners under the shelf are a = atan2(8, 3) ≈ 69.4° at x = −3/2, where the leg is
    /// 4.272 long, and b = atan2(8, 20) ≈ 21.8° at x = 10, where it is 10.770.
    fn vee(end: f64) -> Body {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let leg = |a: (f64, f64), b: (f64, f64), end: f64| {
            extrude_sheet(&xz, &[vec![Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }]], -end, -2.0).unwrap()
        };
        stitch(&[&leg((-1.5, -1.0), (0.0, -5.0), end), &leg((0.0, -5.0), (10.0, -1.0), 8.0)], 0.0).unwrap()
    }

    fn why(end: f64, size: SeamSize) -> Option<String> {
        why_picked(end, size, &[])
    }

    fn why_picked(end: f64, size: SeamSize, picks: &[Vec3]) -> Option<String> {
        let by = SeamsToBlend { size, ends: true, sides: ShortSides::Every };
        no_room(&shelf(8.0), &shelf(10.0), &vee(end), PickedBlend { by, picks }).unwrap()
    }

    /// A round of r takes r/tan(a/2) = 1.443r of the shelf at the left and r/tan(b/2) = 5.193r at
    /// the right, together its 11.5 at r = 1.733. A bevel takes its own sizes: 1 and 4 fit the legs
    /// and the shelf either way round, 1 and 11 don't (11 passes the leg's 10.770, and on the shelf
    /// leaves the other bevel no room). By an angle of 110° at the first face, the bevel at the left
    /// nearly never meets the other face (180 − 110 − 69.4 = 0.6° between them): 97 back along it.
    #[test]
    fn a_blend_has_room_while_its_strips_lie_on_the_faces_and_apart() {
        assert_eq!(why(8.0, SeamSize::Round(1.7)), None);
        assert!(why(8.0, SeamSize::Round(1.76)).is_some_and(|w| w.contains("a round of this size has no room")));
        let bevel = |side: ChamferSide| SeamSize::Bevel { distance: 1.0, side: Some(side), flip: false };
        assert_eq!(why(8.0, bevel(ChamferSide::Distance(4.0))), None);
        assert!(why(8.0, bevel(ChamferSide::Distance(11.0))).is_some_and(|w| w.contains("a chamfer of this size has no room")));
        assert_eq!(why(8.0, bevel(ChamferSide::Angle(90.0_f64.to_radians()))), None);
        assert!(why(8.0, bevel(ChamferSide::Angle(110.0_f64.to_radians()))).is_some());
    }

    /// With the left leg ending at y = 5, the shelf runs on past the left seam's end, so it is
    /// split between the seams, 5.75 from each, to end the round there: the right round's strip
    /// (5.193r) lies on its own piece up to r = 1.107, not at 1.5, though the two strips are clear
    /// of each other (9.95 of 11.5).
    #[test]
    fn a_blend_must_have_room_on_its_own_piece_of_a_face_split_between_two_seams() {
        assert_eq!(why(5.0, SeamSize::Round(1.0)), None);
        assert!(why(5.0, SeamSize::Round(1.5)).is_some_and(|w| w.contains("has no room")));
        assert_eq!(why(8.0, SeamSize::Round(1.5)), None);
    }

    /// The blend at the right takes r/tan(b/2) = 5.193r of the shelf and of the leg (a bevel its own
    /// size), so it covers a point picked 6 from that corner on the shelf (x = 4) from r = 1.1555,
    /// one 7√29/5 = 7.539 from it down the leg (x = 3, z = −3.8) from r = 1.4519, and one 3 from it
    /// (x = 7) from a bevel of 3. Clear of both strips (−1.5 + 2.453 = 0.953 to 10 − 8.827 = 1.173 at
    /// r = 1.7), the pick leaves both blends their room.
    #[test]
    fn a_blend_must_leave_the_points_picked_clear() {
        let on_shelf = |x: f64| Vec3::new(x, 5.0, -1.0);
        let on_leg = |x: f64| Vec3::new(x, 5.0, 0.4 * x - 5.0);
        let bevel = |distance: f64| SeamSize::Bevel { distance, side: None, flip: false };
        let cases = [
            (SeamSize::Round(1.15), on_shelf(4.0), on_leg(0.2), None),
            (SeamSize::Round(1.16), on_shelf(4.0), on_leg(0.2), Some("round of this size would cover the point picked at (4.000, 5.000, -1.000)")),
            (SeamSize::Round(1.7), on_shelf(4.0), on_leg(0.2), Some("(4.000, 5.000, -1.000)")),
            (SeamSize::Round(1.7), on_shelf(1.05), on_leg(0.2), None),
            (SeamSize::Round(1.45), on_shelf(1.05), on_leg(3.0), None),
            (SeamSize::Round(1.46), on_shelf(1.05), on_leg(3.0), Some("(3.000, 5.000, -3.800)")),
            (bevel(2.9), on_shelf(7.0), on_leg(0.2), None),
            (bevel(3.1), on_shelf(7.0), on_leg(0.2), Some("chamfer of this size would cover the point picked at (7.000, 5.000, -1.000)")),
        ];
        for (size, a, b, want) in cases {
            let said = why_picked(8.0, size, &[a, b]);
            assert!(want.map_or(said.is_none(), |w| said.as_deref().is_some_and(|s| s.contains(w))), "{size:?} {a:?} {b:?}: {said:?}");
        }
    }

    /// With the left leg ending at y = 5, the left round of 1 ends there too, square to the seam: it
    /// takes 1.443 of the shelf before y = 5 and nothing past it. So of two points picked 0.5 from
    /// that seam's line, it covers the one at y = 3 and not the one at y = 7.
    #[test]
    fn a_blend_that_ends_partway_covers_nothing_past_its_end() {
        let picked = |y: f64| why_picked(5.0, SeamSize::Round(1.0), &[Vec3::new(-1.0, y, -1.0)]);
        assert!(picked(3.0).is_some_and(|w| w.contains("(-1.000, 3.000, -1.000)")));
        assert_eq!(picked(7.0), None);
    }

    /// One flat face through `corners`, with a hole round `hole` where there is one.
    fn flat(corners: &[(f64, f64, f64)], hole: Option<&[(f64, f64, f64)]>) -> Body {
        let at = |&(x, y, z): &(f64, f64, f64)| Vec3::new(x, y, z);
        let points: Vec<Vec3> = corners.iter().map(at).collect();
        let (o, x) = (points[0], (points[1] - points[0]).normalized().unwrap());
        let n = x.cross(points[2] - points[0]).normalized().unwrap();
        let plane = Plane::new(o, x, n.cross(x)).unwrap();
        let round =
            |points: &[Vec3]| Loop2::polygon(&points.iter().map(|p| Vec2::new((*p - o).dot(x), (*p - o).dot(n.cross(x)))).collect::<Vec<_>>());
        let holes = hole.map(|h| round(&h.iter().map(at).collect::<Vec<_>>())).into_iter().collect();
        patch_region(&plane, &Region2 { outer: round(&points), holes }).unwrap()
    }

    fn why_of(one_side: &Body, regrown: &Body, below: &[&Body], size: SeamSize, picks: &[Vec3]) -> Option<String> {
        let by = SeamsToBlend { size, ends: true, sides: ShortSides::Every };
        no_room(one_side, regrown, &stitch(below, 0.0).unwrap(), PickedBlend { by, picks }).unwrap()
    }

    /// A pick 0.3 off the shelf at x = 6.9, inside the right corner: under it the shelf is clear of a
    /// bevel of 2.9 (from x = 7.1), but the bevel runs from there to 2.9 down the leg, at half the
    /// corner's angle, 10.9°, off the square to the corner's bisector, so it passes 0.253 from the
    /// pick, nearer than the shelf. At 0.1 off (0.200 from its nearest point) it is clear.
    #[test]
    fn a_bevel_covers_a_pick_that_it_passes_nearer_than_the_face() {
        let bevel = SeamSize::Bevel { distance: 2.9, side: None, flip: false };
        let said = |off: f64| why_picked(8.0, bevel, &[Vec3::new(6.9, 5.0, -1.0 - off)]);
        assert!(said(0.3).is_some_and(|w| w.contains("(6.900, 5.000, -1.300)")));
        assert_eq!(said(0.1), None);
        assert_eq!(said(0.0), None);
    }

    /// The shelf over the V, the two and their legs widening from y = 5 ± 2 at x = 10 to 5 ± (2 +
    /// 0.15(10 − x)) at x < 10. The right round of 1 runs out to those sides, 5.193 back from the
    /// seam, so it covers a pick at (5.5, 7.4), 4.5 back and past the seam's end at y = 7, and not
    /// one at (4.5, 7.4), 5.5 back.
    #[test]
    fn a_blend_covers_what_lies_past_the_seams_end_beside_an_oblique_side() {
        let wide = |x: f64| 2.0 + 0.15 * (10.0 - x);
        let strip = |(xa, za): (f64, f64), (xb, zb): (f64, f64)| {
            flat(&[(xa, 5.0 - wide(xa), za), (xb, 5.0 - wide(xb), zb), (xb, 5.0 + wide(xb), zb), (xa, 5.0 + wide(xa), za)], None)
        };
        let shelf = |right: f64| strip((-1.5, -1.0), (right, -1.0));
        let (left, leg) = (strip((-1.5, -1.0), (0.0, -5.0)), strip((0.0, -5.0), (10.0, -1.0)));
        let said = |x: f64| why_of(&shelf(8.0), &shelf(10.0), &[&left, &leg], SeamSize::Round(1.0), &[Vec3::new(x, 7.4, -1.0)]);
        assert!(said(5.5).is_some_and(|w| w.contains("(5.500, 7.400, -1.000)")));
        assert_eq!(said(4.5), None);
    }

    /// A right wall square to the shelf at x = 10, 2 deep at y = 2 and 1 deep at y = 8: a round of r
    /// takes r of it, so 0.95 fits all along, and 1.1 fits up to y = 7.4 but not at the end.
    #[test]
    fn a_blend_must_have_room_up_to_the_ends_of_its_seam() {
        let left = flat(&[(-1.5, 2.0, -1.0), (-1.5, 8.0, -1.0), (-1.5, 8.0, -6.0), (-1.5, 2.0, -6.0)], None);
        let right = flat(&[(10.0, 2.0, -1.0), (10.0, 8.0, -1.0), (10.0, 8.0, -2.0), (10.0, 2.0, -3.0)], None);
        let floor = flat(&[(-1.5, 2.0, -6.0), (-1.5, 8.0, -6.0), (4.0, 8.0, -6.0), (4.0, 2.0, -6.0)], None);
        let foot = flat(&[(4.0, 2.0, -6.0), (4.0, 8.0, -6.0), (10.0, 2.0, -3.0)], None);
        let slope = flat(&[(4.0, 8.0, -6.0), (10.0, 8.0, -2.0), (10.0, 2.0, -3.0)], None);
        let said = |r: f64| why_of(&shelf(8.0), &shelf(10.0), &[&left, &floor, &foot, &slope, &right], SeamSize::Round(r), &[]);
        assert_eq!(said(0.95), None);
        assert!(said(1.1).is_some_and(|w| w.contains("has no room")));
    }

    /// A hole in the V's right leg, well below the round's strip on it (5.193 of its 10.770): no blend
    /// is made on a surface's face with a hole in it yet, so the right side is left.
    #[test]
    fn a_face_with_a_hole_takes_no_blend() {
        let hole = [(2.0, 4.0, -4.2), (3.0, 4.0, -3.8), (3.0, 5.0, -3.8), (2.0, 5.0, -4.2)];
        let left = flat(&[(-1.5, 2.0, -1.0), (0.0, 2.0, -5.0), (0.0, 8.0, -5.0), (-1.5, 8.0, -1.0)], None);
        let leg = |hole| flat(&[(0.0, 2.0, -5.0), (10.0, 2.0, -1.0), (10.0, 8.0, -1.0), (0.0, 8.0, -5.0)], hole);
        let said = |hole| why_of(&shelf(8.0), &shelf(10.0), &[&left, &leg(hole)], SeamSize::Round(1.0), &[]);
        assert_eq!(said(None), None);
        assert!(said(Some(&hole[..])).is_some_and(|w| w.contains("beside a face with a hole in it")));
    }
}
