//! A straight fillet whose joint has an opening in its line or at its end, where its legs do not lie on
//! their parts all along the stretches between: cut to where they do, and what it runs on over told.

use solidcraft_kernel::api::{Vec2, Vec3};
use solidcraft_kernel::{Body, PointClass};

use super::{
    CornerLine, StraightCorner, TOUCH, arr, corner_line, cross, direct, dot, joint_faces, pulled_far_in, pulled_in, straight_section, vadd, vscale,
    vsub,
};
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize};

/// The share of its leg at which a toe is asked whether it lies on its part, as [`super::corner_with_openings`] asks.
const TOE_ASKED: f64 = 0.98;
/// How far past a joint's end a part is looked for, to tell an opening there from the part's own end (mm).
const PAST: f64 = 0.3;

/// A straight joint's line with the stretches a fillet lies on, and which of the two parts one of its toes
/// is off of within them.
struct Stretches {
    line: CornerLine,
    legs: [f64; 2],
    runs: Vec<[f64; 2]>,
    off: [bool; 2],
}

/// The stretches of the straight joint `pick` between two flat faces for a fillet of `size`, each cut back
/// to where both legs lie on their parts. A second opening, under a toe only, does not cut it. `None` for
/// any other joint, one with no opening in its line or at an end, and one whose leg runs off its part at an
/// end that nothing opens.
fn stretches(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Stretches> {
    let (pair, on) = joint_faces(pick, parts)?;
    let bodies = [parts.get(on[0].0)?.1, parts.get(on[1].0)?.1];
    if bodies.iter().zip(&on).any(|(body, o)| body.planar_face(o.1).is_none()) {
        return None;
    }
    let line = corner_line(pair, on, parts)?;
    let CornerLine { root, along, ways, ends: [from, to], .. } = line;
    // (a side at an angle is no opening: the bead is cut along it, [`direct::cut_along`])
    if !line.sides.is_empty() {
        return None;
    }
    let half = Some(((1.0 + dot(ways[0], ways[1])) / 2.0).max(0.0).sqrt()).filter(|h| *h > 1e-6)?;
    let dip = if let FilletFace::Concave { depth } = face { depth } else { 0.0 };
    let legs = match size {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(a) => [(a + dip) / half; 2],
    };
    let whole = direct::straight_runs(bodies, root, along, ways, [from, to])?;
    let at = |t: f64, i: usize, out: f64| Vec3::from(vadd(root, vadd(vscale(along, t), vscale(ways[i], out))));
    let beside = |t: f64, i: usize| bodies[i].face_within(at(t, i, 0.02), TOUCH).ok().flatten().is_some();
    let toe = |t: f64, i: usize| {
        let p = at(t, i, TOE_ASKED * legs[i]);
        bodies[i].face_within(p, TOUCH).ok().flatten().is_some() || matches!(bodies[i].classify_point(p), Ok(PointClass::Inside))
    };
    let holds = |t: f64| [0, 1].iter().all(|&i| beside(t, i) && toe(t, i));
    // whether part `i` is opened at the joint's end `t`: gone just past it, or `cut` in the joint's own line
    // before it (the hole may close right at the end), and its face there again beyond
    let opened = |i: usize, t: f64, way: f64, cut: bool| {
        let of_face = |faces: &[u32]| faces.contains(&(on[i].1 as u32));
        let beyond = |p: Vec3| (dot(vsub(arr(p), root), along) - t) * way > PAST;
        (cut || !beside(t + way * PAST, i))
            && bodies[i].edge_faces_and_points().iter().any(|(faces, points)| of_face(faces) && points.iter().any(|&p| beyond(p)))
    };
    // an end that a part or a leg does not reach is an opening's, or the joint is not cut here
    let mut cut = whole.len() > 1;
    for (end, way, run) in [(from, -1.0, whole.first()?), (to, 1.0, whole.last()?)] {
        let reached = if way < 0.0 { run[0] } else { run[1] };
        // (or a hole leaves less than a leg of the joint after it)
        let in_line = (reached - end).abs() > TOUCH || whole.len() > 1 && run[1] - run[0] < legs[0].max(legs[1]);
        let short = [0, 1].map(|i| !beside(end - way * 0.05, i) || !toe(end - way * 0.05, i));
        if (reached - end).abs() <= TOUCH && short == [false; 2] {
            continue;
        }
        if short == [false; 2] || [0, 1].iter().any(|&i| short[i] && !opened(i, end, way, in_line)) {
            return None;
        }
        cut = true;
    }
    if !cut {
        return None;
    }
    let runs: Vec<[f64; 2]> = whole
        .iter()
        .filter_map(|&[a, b]| {
            let end = |t: f64, way: f64, far: f64| pulled_in(t, way, (a + b) / 2.0, holds).or_else(|| pulled_far_in(t, way, far, holds));
            Some([end(a, 1.0, b)?, end(b, -1.0, a)?])
        })
        .filter(|[a, b]| b - a > 0.1)
        .collect();
    // (asked at least every millimetre, 512 places a stretch at most)
    let places: Vec<f64> = runs
        .iter()
        .flat_map(|&[a, b]| {
            let n = (b - a).ceil().clamp(16.0, 512.0) as u32;
            (1..n).map(move |k| a + (b - a) * f64::from(k) / f64::from(n))
        })
        .collect();
    let off = [0, 1].map(|i| {
        let toes: Vec<Vec3> = places.iter().map(|&t| at(t, i, TOE_ASKED * legs[i])).collect();
        let Ok(on) = bodies[i].points_within_faces(&toes, TOUCH) else { return false };
        on.iter().zip(&toes).any(|(on, &p)| !on && matches!(bodies[i].classify_point(p), Ok(PointClass::Outside)))
    });
    (!runs.is_empty()).then_some(Stretches { line, legs, runs, off })
}

/// The fillet of `size` along such a joint ([`stretches`]).
pub(super) fn laid(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Body> {
    let Stretches { line: CornerLine { root, along, ways, ends, sides }, legs, runs, .. } = stretches(pick, parts, size, face)?;
    let y = cross(along, ways[0]);
    let toes = [Vec2::new(legs[0], 0.0), Vec2::new(legs[1] * dot(ways[1], ways[0]), legs[1] * dot(ways[1], y))];
    let region = straight_section(Vec2::new(0.0, 0.0), toes, face, None)?;
    let frame = solidcraft_kernel::api::Plane { origin: Vec3::from(root), x: Vec3::from(ways[0]), y: Vec3::from(y) };
    let ([from, _], [_, to]) = (*runs.first()?, *runs.last()?);
    let toes = [vscale(ways[0], legs[0]), vscale(ways[1], legs[1])];
    let corner = StraightCorner { run_outs: [None; 2], ends, frame, region, root, along, from, to, toes, runs, sides, follow: None };
    corner.prisms(&corner.region)
}

/// The parts, by their places in `parts`, that such a fillet runs on over an opening of with a toe only.
/// `None` for a joint that is not read here ([`stretches`]).
pub(super) fn under_toes(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize, face: FilletFace) -> Option<Vec<usize>> {
    let off = stretches(pick, parts, size, face)?.off;
    let (_, on) = joint_faces(pick, parts)?;
    Some(on.iter().zip(off).filter(|(_, off)| *off).map(|(o, _)| o.0).collect())
}
