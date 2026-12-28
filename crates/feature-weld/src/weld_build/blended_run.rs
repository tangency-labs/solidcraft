//! Blended toes round a bend (W672): the foot of a bent sheet, inside or outside its bend, alone or with the walls the
//! bend runs on into. The prisms and rings ([`super::quick_fillet`]) stop at a wall that bends away smoothly, and the
//! general builder has no run-out: the weld was refused, and its joints were then built one by one, the bend's as a
//! sliver.
//!
//! The section is extruded along each wall and turned round each bend, the pieces' ends that meet are taken off and
//! the rest is sewn, as round a foot welded all around ([`super::foot`]).

use solidcraft_kernel::api::{Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, EdgeCurveKind, extrude_planar_regions};

use super::tight_bends::{Bend, bend_at};
use super::toe_runs::{self, RunOuts};
use super::{
    BLEND_OVERLAP, FilletFace, FilletPick, FilletSize, TOUCH, WeldNotice, all_touch, cross, direct, dot, end_shapes, fillet_faces, fillet_joints,
    fillet_size, joint_faces, picked, ring_foot, straight_corner, straight_section, vadd, vscale, vsub,
};
use crate::weld::WeldSettings;

type P3 = [f64; 3];

/// Two directions whose cosine is this near 1 are one.
const ALIKE: f64 = 1.0 - 1e-6;

/// One joint of the foot, the same section all along it.
struct Stretch {
    /// Its two ends on the foot, and the way out of the wall over the floor at each.
    ends: [P3; 2],
    outs: [P3; 2],
    /// The legs on the floor and up the wall, and how far each toe can run out.
    legs: [f64; 2],
    runs: RunOuts,
    long: f64,
    /// `None`: straight.
    bend: Option<Bend>,
}

/// Whether the fillet `s` with blended toes lies on nothing but bends of sheets that stand on a flat face, and
/// [`laid`] lays it: a bend clicked without its walls, which else is the curved builder's (W745). Not the end of a
/// bar across a pipe, the same joint but on a round that runs on past it, nor a throat with penetration (s).
pub(super) fn alone(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if !s.blend_toes || s.all_around || s.size.contains_key("s") || end_shapes(s) != [End::Square; 2] {
        return false;
    }
    let (Ok(size), (face, None), Ok(line)) = (fillet_size(s), fillet_faces(s), picked(s, "line", parts)) else { return false };
    let (joints, left_out) = fillet_joints(&line, parts);
    // (the round wall ends at the joint: its own edge runs along it)
    let ends_there = |pick: &FilletPick| {
        bend_at(pick, parts).is_some_and(|Bend { ring, arc: [a, b], on }| {
            let (body, (foot, _)) = (parts[on[1]].1, ring_foot(ring.centre, ring.radius, ring.y, ring.z, 0.5 * (a + b)));
            let edge = body.nearest_edge(foot.into(), TOUCH).ok().flatten().filter(|(_, off)| *off <= TOUCH);
            edge.is_some_and(|(edge, _)| matches!(body.edge_curve_kind(edge), EdgeCurveKind::Circle { .. }))
        })
    };
    left_out == 0 && joints.iter().all(ends_there) && laid(&joints, parts, size, face, s.overlap.unwrap_or(BLEND_OVERLAP)).is_some()
}

/// The fillet of `size` along `picks`, feet on one floor, its toes run out `asked`: a body for each row of joints that
/// run on into each other, how long they are together, and what is told of the toes. `None` where none of them goes
/// round a bend, and for what this does not lay: two that meet at a corner, a wall that leans, an opening, a leg that
/// runs off its part.
pub(super) fn laid(
    picks: &[FilletPick],
    parts: &[(&str, &Body)],
    size: FilletSize,
    face: FilletFace,
    asked: f64,
) -> Option<(Vec<Body>, f64, Vec<WeldNotice>)> {
    let bends: Vec<Option<Bend>> = picks.iter().map(|pick| bend_at(pick, parts)).collect();
    let (floor, up) = bends.iter().flatten().next().map(|bend| (bend.on[0], bend.ring.n))?;
    let read = |(pick, bend): (&FilletPick, Option<Bend>)| match bend {
        Some(bend) => round(bend, parts, (floor, up), size, face, asked),
        None => straight(pick, parts, (floor, up), size, face, asked),
    };
    let stretches = picks.iter().zip(bends).map(read).collect::<Option<Vec<Stretch>>>()?;
    let legs = stretches.first()?.legs;
    if stretches.iter().any(|s| (s.legs[0] - legs[0]).abs().max((s.legs[1] - legs[1]).abs()) > 1e-6) {
        return None;
    }
    // the ends that meet, and the row each joint is in, by its first one
    let mut met = vec![[false; 2]; stretches.len()];
    let mut row: Vec<usize> = (0..stretches.len()).collect();
    for (i, p) in stretches.iter().enumerate() {
        for (j, q) in stretches.iter().enumerate().skip(i + 1) {
            for (a, b) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let off = vsub(p.ends[a], q.ends[b]);
                if dot(off, off) > 1e-6 {
                    continue;
                }
                if dot(p.outs[a], q.outs[b]) < ALIKE || met[i][a] || met[j][b] {
                    return None;
                }
                (met[i][a], met[j][b]) = (true, true);
                let (keep, gone) = (row[i].min(row[j]), row[i].max(row[j]));
                row.iter_mut().filter(|r| **r == gone).for_each(|r| *r = keep);
            }
        }
    }
    // (one section all along a row: each toe as far as it goes everywhere on it)
    let least = |first: usize, k: usize| {
        let own = stretches.iter().zip(&row).filter(|(_, r)| **r == first).map(|(s, _)| s.runs[k]);
        own.reduce(|a, b| a.zip(b).map(|(a, b)| f64::min(a, b))).flatten()
    };
    let (mut bodies, mut told): (Vec<Body>, Vec<WeldNotice>) = (Vec::new(), Vec::new());
    for first in (0..stretches.len()).filter(|&k| row[k] == k) {
        let runs: RunOuts = [least(first, 0), least(first, 1)];
        if runs.iter().all(Option::is_none) {
            return None;
        }
        if let Some(short) = toe_runs::told(asked, runs)
            && !told.contains(&short)
        {
            told.push(short);
        }
        let own = stretches.iter().zip(&met).zip(&row).filter(|(_, r)| **r == first);
        let mut skins = own.map(|((s, met), _)| s.skin(up, face, runs, *met)).collect::<Option<Vec<Body>>>()?;
        if skins.len() == 1 {
            bodies.append(&mut skins);
            continue;
        }
        let bead = solidcraft_kernel::stitch(&skins.iter().collect::<Vec<_>>(), 0.0).ok()?;
        if bead.open_edge_count().ok()? != 0 || bead.lumps().ok()?.len() != 1 {
            return None;
        }
        bodies.push(bead);
    }
    Some((bodies, stretches.iter().map(|s| s.long).sum(), told))
}

/// The section with `legs` on the floor and up the wall, x up from the floor and y away from the wall, which stands at
/// `off`; `way`: 1 where the floor under it lies at more than that, else -1.
fn section([off, way]: [f64; 2], legs: [f64; 2], face: FilletFace, runs: RunOuts) -> Option<Region2> {
    let toes = [Vec2::new(0.0, off + way * legs[0]), Vec2::new(legs[1], off)];
    toe_runs::section(toes, runs, |run| straight_section(Vec2::new(0.0, off), toes, face, run))
}

/// The joint `pick` names along a flat wall that stands square on the floor `up` of part `floor`.
fn straight(pick: &FilletPick, parts: &[(&str, &Body)], (floor, up): (usize, P3), size: FilletSize, face: FilletFace, asked: f64) -> Option<Stretch> {
    let (pair, on) = joint_faces(pick, parts)?;
    let under = on.iter().position(|(part, _, n)| *part == floor && dot(*n, up) > ALIKE)?;
    let out = on[1 - under].2;
    let c = straight_corner(pair, on, parts, size, face, Some(asked), false).filter(|c| c.sides.is_empty())?;
    if dot(out, up).abs() > 1e-6 {
        return None;
    }
    let leg = |k: usize| dot(c.toes[k], c.toes[k]).sqrt();
    Some(Stretch {
        ends: [c.from, c.to].map(|t| vadd(c.root, vscale(c.along, t))),
        outs: [out; 2],
        legs: [leg(under), leg(1 - under)],
        runs: [c.run_outs[under], c.run_outs[1 - under]],
        long: c.to - c.from,
        bend: None,
    })
}

/// The joint round `bend`, on the floor `up` of part `floor`. `None` where the legs reach the axis of an inside bend or run
/// off a part.
fn round(bend: Bend, parts: &[(&str, &Body)], (floor, up): (usize, P3), size: FilletSize, face: FilletFace, asked: f64) -> Option<Stretch> {
    let (ring, legs) = (&bend.ring, bend.legs(size, face));
    if bend.on[0] != floor || dot(ring.n, up) < ALIKE {
        return None;
    }
    let feet = bend.feet(bend.arc);
    let on_floor = |far: f64| {
        let toes: Vec<P3> = feet.iter().map(|&(foot, radial)| vadd(foot, vscale(radial, ring.out * far))).collect();
        all_touch(parts[bend.on[0]].1, &toes)
    };
    let on_wall = |far: f64| {
        let toes: Vec<P3> = feet.iter().map(|&(foot, _)| vadd(foot, vscale(ring.n, far))).collect();
        all_touch(parts[bend.on[1]].1, &toes)
    };
    // (inside the bend the bead, with its convex face, stays off the axis)
    let high = if let FilletFace::Convex { height } = face { height } else { 0.0 };
    let clear = |run: f64| ring.out > 0.0 || legs[0] + high + run < ring.radius;
    let beside = on_floor(direct::BESIDE) && on_wall(direct::BESIDE);
    if !beside || !clear(0.0) || !on_floor(direct::TOE_ASKED * legs[0]) || !on_wall(direct::TOE_ASKED * legs[1]) {
        return None;
    }
    let whole = |run: Option<f64>| section([ring.radius, ring.out], legs, face, [run; 2]);
    let runs = toe_runs::fitted(asked, whole, [&|run: f64| clear(run) && on_floor(legs[0] + run), &|run: f64| on_wall(legs[1] + run)])?;
    let ends = bend.arc.map(|angle| ring_foot(ring.centre, ring.radius, ring.y, ring.z, angle));
    Some(Stretch {
        ends: ends.map(|(foot, _)| foot),
        outs: ends.map(|(_, radial)| vscale(radial, ring.out)),
        legs,
        runs,
        long: (bend.arc[1] - bend.arc[0]) * ring.radius,
        bend: Some(bend),
    })
}

impl Stretch {
    /// Its bead, open at the ends that are `met` by another.
    fn skin(&self, up: P3, face: FilletFace, runs: RunOuts, met: [bool; 2]) -> Option<Body> {
        let bead = match &self.bend {
            Some(Bend { ring, arc, .. }) => {
                let region = section([ring.radius, ring.out], self.legs, face, runs)?;
                direct::turned(ring, &region, &[*arc], [0.1 * self.legs[1], ring.radius + ring.out * 0.1 * self.legs[0]])?
            }
            None => {
                let frame = Plane { origin: Vec3::from(self.ends[0]), x: Vec3::from(up), y: Vec3::from(self.outs[0]) };
                let far = dot(vsub(self.ends[1], self.ends[0]), cross(up, self.outs[0]));
                extrude_planar_regions(&frame, &[section([0.0, 1.0], self.legs, face, runs)?], far.min(0.0), far.max(0.0)).ok()?
            }
        };
        // each such end's flat face, by a point well in it
        let end = |k: usize| {
            let place = vadd(vscale(self.outs[k], 0.1 * self.legs[0]), vscale(up, 0.1 * self.legs[1]));
            bead.nearest_face(vadd(self.ends[k], place).into()).map(|(_, face)| face)
        };
        let open: Vec<usize> = (0..2).filter(|&k| met[k]).map(end).collect::<Option<_>>()?;
        if open.is_empty() { Some(bead) } else { solidcraft_kernel::remove_faces(&bead, &open).ok() }
    }
}
