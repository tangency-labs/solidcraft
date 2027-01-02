//! How high a fillet's convex face, or how deep its concave one, may be (#24180 W376). Past a height a
//! convex face leans out over its own toes: the angle between it and the part is under 90° there, less
//! than ISO 5817:2023 Table 1 no. 1.12 (505) asks of a fillet at level D, the lowest (C asks 100°, B
//! 110°). Past a depth a concave face dips into the part. Neither builds in lengths or round a corner.
//! A face past that is drawn at the most that fits and the user told, not refused.

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    FilletFace, FilletPick, FilletSize, Ring, WeldNotice, all_touch, direct, dot, far_pick, fitted, joint_faces, leg_room, most_round_a_ball,
    quick_fillet, ring_at, sized, stand_apart, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;

/// The share of the most that fits a face is drawn at, as the crest the kernel names is.
const UNDER: f64 = 0.98;

/// The weld `s`, one side of it (`far`: the other one), with its `face` as high or deep as fits every
/// joint of `picks` between two flat faces or square round a cylinder, and what the user is told.
/// `None` where it fits as asked. `apart`: a joint far narrower than the others gets a bead of its own size,
/// so its own face too ([`own`]), and the others keep the one asked (W487).
pub(super) fn lowered(
    s: &WeldSettings,
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    far: bool,
    apart: bool,
) -> Option<(WeldSettings, WeldNotice)> {
    let joint = |pick: &FilletPick| if far { far_pick(pick, parts).unwrap_or(*pick) } else { *pick };
    let each: Vec<(f64, f64)> = picks.iter().filter_map(|pick| most(&joint(pick), parts, size, face, false)).collect();
    let narrow = |share: f64| apart && share < sized::LEAST;
    let others = each.iter().any(|(_, share)| !narrow(*share));
    let most = each.iter().filter(|(_, share)| !(others && narrow(*share))).map(|(most, _)| *most).reduce(f64::min)?;
    lower(s, face, most)
}

/// [`lowered`] for a bead of `size` itself on a stretch of the joint `pick` alone, whatever size fits beside the
/// rest of that joint.
pub(super) fn lowered_alone(
    s: &WeldSettings,
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
) -> Option<(WeldSettings, WeldNotice)> {
    let (most, _) = most(pick, parts, size, face, true)?;
    lower(s, face, most)
}

/// The weld `s` with its `face` a little under the `most` that fits, and what the user is told. `None` where it
/// fits as asked.
fn lower(s: &WeldSettings, face: FilletFace, most: f64) -> Option<(WeldSettings, WeldNotice)> {
    let asked = match face {
        FilletFace::Flat => return None,
        FilletFace::Convex { height: h } | FilletFace::Concave { depth: h } => h,
    };
    if most <= 0.0 || asked <= most {
        return None;
    }
    let used = UNDER * most;
    let mut lower = s.clone();
    lower.size.insert("h".to_owned(), used);
    Some((lower, told(face, asked, used)))
}

/// `face` as high or deep as fits the joint `pick` alone, at the size that fits there, and what the user is
/// told. `None` where it fits as asked.
pub(super) fn own(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<(FilletFace, WeldNotice)> {
    let (FilletFace::Convex { height: asked } | FilletFace::Concave { depth: asked }) = face else { return None };
    let (most, _) = most(pick, parts, size, face, false).filter(|(most, _)| *most > 0.0 && *most < asked)?;
    let used = UNDER * most;
    let lower = if let FilletFace::Convex { .. } = face { FilletFace::Convex { height: used } } else { FilletFace::Concave { depth: used } };
    Some((lower, told(face, asked, used)))
}

/// `face`, refused by the kernel at `size` as past the `most` that fits, a little under that, and what the
/// user is told.
pub(super) fn under(size: FilletSize, face: FilletFace, most: f64) -> (FilletFace, WeldNotice) {
    match face {
        FilletFace::Concave { depth } => {
            // (a throat's legs are longer by the dip, and what fits grows with them)
            let most = match size {
                FilletSize::Throat(a) => with_its_dip(most / (a + depth), a),
                FilletSize::Legs(_) => most,
            };
            (FilletFace::Concave { depth: UNDER * most }, told(face, depth, UNDER * most))
        }
        FilletFace::Convex { height } => (FilletFace::Convex { height: UNDER * most }, told(face, height, UNDER * most)),
        FilletFace::Flat => (face, told(face, 0.0, 0.0)),
    }
}

/// The deepest dip under a throat `a` where `share` of the throat and the dip together fits.
fn with_its_dip(share: f64, a: f64) -> f64 {
    share * a / (1.0 - share)
}

fn told(face: FilletFace, asked: f64, used: f64) -> WeldNotice {
    match face {
        FilletFace::Concave { .. } => WeldNotice::FaceDepthReduced { asked, depth: used },
        _ => WeldNotice::FaceHeightReduced { asked, height: used },
    }
}

/// The most the height or depth of `face` may be on the joint `pick` at `size`, or, without `at_asked`, at the size
/// that fits there where that is smaller ([`fitted::largest`]), and the share of `size` that is. `None` for a joint
/// not read here.
/// shortcut: not on a cylinder lying along the face, nor across a gap; the kernel's own words are read
/// there.
fn most(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace, at_asked: bool) -> Option<(f64, f64)> {
    let (pair, on) = joint_faces(pick, parts)?;
    if let Some(most) = most_round_a_ball(pair, on, parts, size, face) {
        return Some((most, 1.0));
    }
    let (na, nb) = (on[0].2, on[1].2);
    // up each face from the joint, and a point on it
    let ta = vunit(vsub(nb, vscale(na, dot(na, nb))))?;
    let tb = vunit(vsub(na, vscale(nb, dot(na, nb))))?;
    let root = match (face_surface(parts[on[0].0].1, on[0].1)?, face_surface(parts[on[1].0].1, on[1].1)?) {
        (FaceSurface::Plane { .. }, FaceSurface::Plane { .. }) => {
            let slope = dot(ta, nb);
            if slope < 1e-6 || stand_apart(pick, parts) {
                return None;
            }
            vadd(pair[0], vscale(ta, dot(vsub(pair[1], pair[0]), nb) / slope))
        }
        _ => {
            let Ring { centre, radius, out, flat, .. } = ring_at(pair, on, parts)?;
            vadd(centre, vscale(on[1 - flat].2, out * radius))
        }
    };
    let half = Some(((1.0 + dot(ta, tb)) / 2.0).max(0.0).sqrt()).filter(|half| *half > 1e-6)?;
    let (asked, convex) = match face {
        FilletFace::Flat => return None,
        FilletFace::Convex { height } => (height, true),
        FilletFace::Concave { depth } => (depth, false),
    };
    let room = |legs: [f64; 2]| direct::height_room([vscale(ta, legs[0]), vscale(tb, legs[1])], convex);
    let (legs, at_size) = match size {
        FilletSize::Legs(legs) => (legs, room(legs)?),
        FilletSize::Throat(a) => {
            let share = room([1.0 / half; 2])?;
            if convex { ([a / half; 2], share * a) } else { ([(a + asked) / half; 2], with_its_dip(share, a)) }
        }
    };
    if at_asked {
        return Some((at_size, 1.0));
    }
    // no smaller leg matters where the parts reach as far as the least that takes the face asked
    let least = asked / at_size;
    if least <= 1.0 {
        let reaches = |i: usize, way: [f64; 3]| all_touch(parts[on[i].0].1, &[vadd(root, vscale(way, least * legs[i]))]);
        if reaches(0, ta) && reaches(1, tb) {
            return Some((at_size, 1.0));
        }
    }
    // the legs that fit, read with a flat face
    let flat = FilletSize::Legs(legs);
    if quick_fillet(pick, parts, flat, FilletFace::Flat, None).is_some() {
        return Some((at_size, 1.0));
    }
    // (a leg on a rounded edge is no prism of that builder: how far the other one reaches)
    let short = || leg_room(pick, parts, flat, FilletFace::Flat).map(|room| room.share);
    let Some(k) = fitted::largest(pick, parts, flat, FilletFace::Flat, None).map(|(_, k)| k).or_else(short) else {
        return Some((at_size, 1.0));
    };
    Some((at_size.min(room(legs.map(|leg| k * leg))?), k))
}
