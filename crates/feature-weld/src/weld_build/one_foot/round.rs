//! The feet of a round part's joint: the arcs that openings in its wall (a tube with a mouse hole) cut its ring in.
//!
//! Across a gap they are read at the wall's own foot (W584).
//!
//! shortcut: a ring square on a flat face. On a curved face, of a tilted tube, and beside a rolled tube's slit a
//! click still welds every arc; upgrade when one of those must mean one foot too.

use std::f64::consts::TAU;

use solidcraft_kernel::{Body, affine};

use super::super::{Ring, TOUCH, arr, distance_within, ring_at, ring_foot, tack_paths, vadd, vscale};
use super::{Named, Path};
use crate::weld_joints::DEFAULT_REACH_MM;

/// How far round the ring one chord goes for its arc, where the foot nearest a click is looked for.
const CHORD: f64 = TAU / 36.0;

/// One arc of a round foot.
pub(super) struct Arc {
    /// Chords from end to end, their ends on the ring.
    pub(super) chords: Vec<Path>,
    pub(super) length: f64,
}

/// How far off the flat face of the joint `named` its round wall ends; 0 where the two touch, where the wall goes on below
/// that face, and further off than a fillet bridges.
fn gap((pair, on): &Named, parts: &[(&str, &Body)]) -> Option<f64> {
    let ring = ring_at(*pair, *on, parts)?;
    let (part, wall, _) = on[1 - ring.flat];
    let edges = parts[part].1.edge_faces_and_points();
    let points = edges.iter().filter(|(faces, _)| faces.contains(&(wall as u32))).flat_map(|(_, points)| points);
    let low = points.map(|&p| affine::distance_along(ring.centre, ring.n, arr(p))).fold(f64::INFINITY, f64::min);
    Some(if low > TOUCH && low <= DEFAULT_REACH_MM { low } else { 0.0 })
}

/// The arcs of the ring the joint `named` runs along, those of each foot together, in order round it. As under a
/// straight wall an opening parts two feet only where nothing stands in it. `None` for one foot, and any other joint.
pub(super) fn feet(named: &Named, parts: &[(&str, &Body)]) -> Option<Vec<Vec<Arc>>> {
    let gap = gap(named, parts)?;
    let (Ring { n, centre, radius, y, z, .. }, runs) = tack_paths::arcs(named.0, named.1, parts, gap)?;
    let at = |angle: f64| ring_foot(centre, radius, y, z, angle).0;
    let count = runs.len();
    // the opening past each arc, up to the next one
    let open: Vec<f64> = (0..count).map(|i| (runs[(i + 1) % count][0] - runs[i][1]).rem_euclid(TAU)).collect();
    // (read just over the wall's foot: the floor lies in every opening of the wall)
    let stands = |i: usize| {
        let over = vadd(at(runs[i][1] + 0.5 * open[i]), vscale(n, gap + 2.0 * TOUCH));
        parts.iter().any(|(_, body)| distance_within(body, over, TOUCH) <= TOUCH)
    };
    let ends: Vec<bool> = (0..count).map(|i| !stands(i)).collect();
    // (begun past the longest opening, so that a short one never lies between the last foot and the first)
    let last = (0..count).filter(|&i| ends[i]).max_by(|&i, &j| open[i].total_cmp(&open[j]))?;
    let arc = |[from, to]: [f64; 2]| {
        let steps = ((to - from) / CHORD).ceil().max(1.0) as u32;
        let place = |k: u32| at(from + (to - from) * f64::from(k) / f64::from(steps));
        Arc { chords: (0..steps).map(|k| [place(k), place(k + 1)]).collect(), length: (to - from) * radius }
    };
    let mut feet: Vec<Vec<Arc>> = vec![Vec::new()];
    for i in (1..=count).map(|k| (last + k) % count) {
        feet.last_mut()?.push(arc(runs[i]));
        if ends[i] && i != last {
            feet.push(Vec::new());
        }
    }
    (feet.len() > 1).then_some(feet)
}
