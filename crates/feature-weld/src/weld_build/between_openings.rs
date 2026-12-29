//! A straight fillet whose joint has an opening in its line or at its end, where its legs do not lie on
//! their parts all along the stretches between: cut to where they do, and what it runs on over told.

use solidcraft_kernel::api::{Vec2, Vec3};
use solidcraft_kernel::{Body, PointClass};

use super::{
    CornerLine, StraightCorner, TOUCH, arr, corner_line, cross, direct, dot, joint_faces, pulled_far_in_each, pulled_in_each, straight_section, vadd,
    vscale, vsub,
};
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize};

/// The share of its leg at which a toe is asked whether it lies on its part, as [`super::corner_with_openings`] asks.
const TOE_ASKED: f64 = 0.98;
/// How far past a joint's end a part is looked for, to tell an opening there from the part's own end (mm).
const PAST: f64 = 0.3;

/// Where each of `points` lies against `body`, asked all at once. One the kernel cannot tell is `None`.
fn classes(body: &Body, points: &[Vec3]) -> Vec<Option<PointClass>> {
    if points.is_empty() {
        return Vec::new();
    }
    match body.classify_points(points) {
        Ok(found) if found.len() == points.len() => found.into_iter().map(Some).collect(),
        // (one it refuses is no answer for the others)
        _ => points.iter().map(|&p| body.classify_point(p).ok()).collect(),
    }
}

/// The legs of a fillet along a straight joint of two `bodies`: its line from `root` `along`, and the way
/// out on each part with the leg there.
pub(super) struct Legs<'a> {
    pub(super) bodies: [&'a Body; 2],
    pub(super) root: [f64; 3],
    pub(super) along: [f64; 3],
    pub(super) ways: [[f64; 3]; 2],
    pub(super) legs: [f64; 2],
}

impl Legs<'_> {
    /// The point `out` from the joint on part `i`, `t` along it.
    fn at(&self, t: f64, i: usize, out: f64) -> Vec3 {
        Vec3::from(vadd(self.root, vadd(vscale(self.along, t), vscale(self.ways[i], out))))
    }

    /// Whether both parts lie beside the joint and each toe lies on its part at each of `places`. A toe in
    /// its part's material holds too, where the face rises past the flat (an I-beam web's root radius under
    /// the toe, item 23: the bead runs onto it); one in the air, past a sheet's edge, does not. Each part
    /// is asked once for all its points.
    pub(super) fn hold(&self, places: &[f64]) -> Vec<bool> {
        let mut held = vec![true; places.len()];
        for (out, inside) in [([0.02; 2], false), (self.legs.map(|leg| leg * TOE_ASKED), true)] {
            for (i, body) in self.bodies.iter().enumerate() {
                let which: Vec<usize> = (0..places.len()).filter(|&k| held[k]).collect();
                let points: Vec<Vec3> = which.iter().map(|&k| self.at(places[k], i, out[i])).collect();
                let found = body.points_within_faces(&points, TOUCH).unwrap_or_default();
                let on = |n: usize| found.get(n) == Some(&true);
                let off: Vec<Vec3> = points.iter().enumerate().filter(|&(n, _)| inside && !on(n)).map(|(_, &p)| p).collect();
                let mut off = classes(body, &off).into_iter();
                for (n, k) in which.into_iter().enumerate() {
                    held[k] = on(n) || inside && off.next() == Some(Some(PointClass::Inside));
                }
            }
        }
        held
    }

    /// `runs` with each end pulled in to where the legs lie on their parts, without those that have no
    /// such place. The joint's own two ends only where `ends` says so.
    pub(super) fn pulled_runs(&self, runs: &[[f64; 2]], ends: [bool; 2]) -> Vec<[f64; 2]> {
        let hold = |places: &[f64]| self.hold(places);
        let last = runs.len().saturating_sub(1);
        // (each end to pull in: its run, which end of it, from where, which way, and the run's other end)
        let pulled: Vec<(usize, usize, f64, f64, f64)> = runs
            .iter()
            .enumerate()
            .flat_map(|(k, &[a, b])| [(k, 0, a, 1.0, b), (k, 1, b, -1.0, a)])
            .filter(|&(k, end, ..)| !(k == 0 && end == 0 && !ends[0] || k == last && end == 1 && !ends[1]))
            .collect();
        let near: Vec<(f64, f64, f64)> = pulled.iter().map(|&(_, _, at, way, far)| (at, way, (at + far) / 2.0)).collect();
        let mut found = pulled_in_each(&near, hold);
        let missed: Vec<usize> = (0..pulled.len()).filter(|&n| found[n].is_none()).collect();
        let far: Vec<(f64, f64, f64)> = missed.iter().map(|&n| (pulled[n].2, pulled[n].3, pulled[n].4)).collect();
        for (n, end) in missed.into_iter().zip(pulled_far_in_each(&far, hold)) {
            found[n] = end;
        }
        let mut out: Vec<Option<[f64; 2]>> = runs.iter().copied().map(Some).collect();
        for ((k, end, ..), found) in pulled.into_iter().zip(found) {
            match (&mut out[k], found) {
                (Some(run), Some(t)) => run[end] = t,
                (run, _) => *run = None,
            }
        }
        out.into_iter().flatten().collect()
    }
}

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
    let asked = Legs { bodies, root, along, ways, legs };
    let at = |t: f64, i: usize, out: f64| asked.at(t, i, out);
    let beside = |t: f64, i: usize| bodies[i].face_within(at(t, i, 0.02), TOUCH).ok().flatten().is_some();
    let toe = |t: f64, i: usize| {
        let p = at(t, i, TOE_ASKED * legs[i]);
        bodies[i].face_within(p, TOUCH).ok().flatten().is_some() || matches!(bodies[i].classify_point(p), Ok(PointClass::Inside))
    };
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
    let runs: Vec<[f64; 2]> = asked.pulled_runs(&whole, [true, true]).into_iter().filter(|[a, b]| b - a > 0.1).collect();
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
        let off: Vec<Vec3> = on.iter().zip(&toes).filter(|(on, _)| !**on).map(|(_, &p)| p).collect();
        classes(bodies[i], &off).contains(&Some(PointClass::Outside))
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
