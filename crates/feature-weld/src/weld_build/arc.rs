//! The passes of a length of a ring: a From/To or an intermittent length round a rod or a tube
//! ([`BeadArc`]), its section turned as far round the axis as the bead runs, not all the way.

use std::f64::consts::TAU;

use cad_geom::det::DetMath;
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::Body;
use solidcraft_kernel::api::{Plane, Vec3};

use super::{OFF_JOINT, PassJoint, PassRefusal, Section, TOUCH, arr, cross, dot, rotate_about_m, vsub};

/// The steps an edge of the bead is followed round the axis in: none turns half way round.
const STEPS: u32 = 64;

const NO_AXIS: PassRefusal = PassRefusal::Invalid("a length of a ring with no axis");

/// A bead that runs part of the way round a ring.
pub(super) struct BeadArc {
    /// The ring's joint where the bead's section is read, between its ends.
    pub(super) joint: PassJoint,
    /// The turns about the ring's axis (right hand) from there to the bead's two ends.
    ends: [f64; 2],
}

impl BeadArc {
    /// `bead` as it lies along part of the ring `joint`; `None` for a straight joint, a bead all the
    /// way round, and one that does not lie on this joint.
    pub(super) fn of(joint: &PassJoint, bead: &Body) -> Option<Self> {
        let [from, to] = ends_round(joint, bead)?;
        // (half way, or a little off it: the kernel gives no section along a bead's seam)
        [0.5, 0.4].into_iter().find_map(|t| {
            let at = from + t * (to - from);
            let joint = joint.turned(at)?;
            let here = joint.section(bead, &joint.frame).is_ok_and(|read| read.near(Vec3::from(joint.root), OFF_JOINT + 0.1));
            here.then_some(Self { joint, ends: [from - at, to - at] })
        })
    }

    /// The bead's section read in `frame` (this joint's, or it turned), run from its one end to its
    /// other.
    // shortcut: tapered or rounded ends, or a bead cut slanting by a part, are refused, and the bead
    // drawn whole with the notice; upgrade by cutting each pass to the bead, as a straight weld's are
    pub(super) fn section(&self, bead: &Body, frame: &Plane) -> Result<Section, PassRefusal> {
        let (axis, _) = self.joint.ring.ok_or(NO_AXIS)?;
        let read = self.joint.section(bead, frame)?;
        let (height, _, area) = read.size()?;
        let [from, to] = self.ends;
        // well inside where an end would be shaped: a taper is as long as the bead is high
        let off = 0.25 * height / radius_of(&self.joint).max(TOUCH);
        for at in [from + off, to - off] {
            let there = self.joint.turned(at).ok_or(NO_AXIS)?;
            let (_, _, own) = there.section(bead, &there.frame)?.size()?;
            if (own - area).abs() > 1e-4 * area.abs().max(1e-9) {
                return Err(PassRefusal::Invalid("a length of a ring whose section changes along it"));
            }
        }
        let start = self.start();
        let turn = |v: Vec3| Vec3::from(rotate_about_m(arr(v), axis, start));
        Ok(read.part_way(Plane { origin: frame.origin, x: turn(frame.x), y: turn(frame.y) }, to - from))
    }

    /// The joint's root at the end the section is run from, in whose plane [`Self::section`] lies.
    pub(super) fn root(&self) -> [f64; 3] {
        self.joint.turned(self.start()).map_or(self.joint.root, |there| there.root)
    }

    /// Which of the two ends its passes are run from: the kernel turns a section the way its plane's
    /// normal points (a frame turned for layers side by side keeps its normal).
    fn start(&self) -> f64 {
        let normal = arr(self.joint.frame.normal());
        let ahead = self.joint.ring.is_none_or(|(axis, out)| dot(cross(axis, out), normal) >= 0.0);
        self.ends[usize::from(!ahead)]
    }
}

/// How far the ring `joint`'s root lies from its axis.
fn radius_of(joint: &PassJoint) -> f64 {
    let w = vsub(joint.root, arr(joint.frame.origin));
    dot(w, w).sqrt()
}

/// Where `bead` starts and ends round the axis of the ring `joint`, as turns from the joint (right
/// hand), read from how far each of its edges runs round it; `None` for a straight joint and for a
/// bead that leaves no opening.
pub(super) fn ends_round(joint: &PassJoint, bead: &Body) -> Option<[f64; 2]> {
    let (axis, out) = joint.ring?;
    let (centre, side) = (arr(joint.frame.origin), cross(axis, out));
    let mut runs: Vec<[f64; 2]> = Vec::new();
    for curve in (0..bead.edge_count()).filter_map(|e| bead.edge_curve(e)) {
        let [a, b] = curve.interval();
        let mut run: Option<(f64, [f64; 2])> = None;
        for p in (0..=STEPS).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / f64::from(STEPS))) {
            let w = vsub(arr(p), centre);
            let turn = dot(w, side).det_atan2(dot(w, out));
            run = Some(match run {
                None => (turn, [turn; 2]),
                Some((last, [lo, hi])) => {
                    // (on from the last one, the short way)
                    let turn = turn + TAU * ((last - turn) / TAU).round();
                    (turn, [lo.min(turn), hi.max(turn)])
                }
            });
        }
        runs.extend(run.map(|r| r.1));
    }
    let base = runs.first()?[0];
    // every run from `base` on, and a turn before that: one may run over `base` again
    let mut round: Vec<[f64; 2]> = runs
        .iter()
        .flat_map(|&[lo, hi]| {
            let turns = TAU * ((lo - base) / TAU).floor();
            [[lo - turns, hi - turns], [lo - turns - TAU, hi - turns - TAU]]
        })
        .collect();
    round.push([base + TAU; 2]);
    round.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let (mut end, mut widest, mut ends) = (base, TOUCH / radius_of(joint).max(TOUCH), None);
    for [lo, hi] in round {
        if lo - end > widest {
            (widest, ends) = (lo - end, Some([lo, end + TAU]));
        }
        end = end.max(hi);
    }
    ends
}
