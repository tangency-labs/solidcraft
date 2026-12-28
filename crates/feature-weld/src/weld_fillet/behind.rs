//! Joints that run on behind another part at a corner of the path (B11-4): two walls butted on a
//! plate, one past the other's end. The faces meet all along the wall that runs on, but the bead
//! ends at the corner, where the other wall's joint starts. Cut back to there the two meet end to
//! end, one path, as on the same corner in one part.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::{Between, JointRead, Meet, Placed};
use solidcraft_kernel::{Body, PointClass, affine};

use super::openings::{between, far, straight};
use super::{edge_ends, ends_of};
use crate::weld_build::TOUCH;

/// A joint, its number, and its faces' angle, middle and range of angles where a face pick read them.
type PlacedJoint = (Placed, usize, Option<(f64, Vec3, [f64; 2])>);
/// What a face pick read of its joint: how many there are, its length, its ends, points along it.
type Read = (usize, f64, [Vec3; 2], Vec<[f64; 3]>);

/// Cuts each straight joint between two parts of `placed` that another joint's end stands on to its
/// stretches outside the parts, each a joint of its own under the same number, with its `reads` (one
/// for each joint between parts, in order) and its `pieces`.
// shortcut: an edge of one part (`Placed::Run`) that runs on under a third part stays whole; upgrade
// when the kernel takes a line between two faces of one part
pub(super) fn cut_back(
    parts: &[&Body],
    placed: &mut Vec<PlacedJoint>,
    reads: &mut Vec<Read>,
    pieces: &mut Vec<(usize, Vec<JointRead>)>,
    reach: f64,
) {
    if placed.len() < 2 {
        return;
    }
    let mut read = reads.iter();
    let lines: Vec<Option<JointRead>> = placed
        .iter()
        .map(|(joint, ..)| match joint {
            Placed::Run { part, run } => {
                let ends = ends_of(edge_ends(parts.get(*part)?, run.edge)?);
                Some(JointRead { ends, length: far(ends[0], ends[1]) })
            }
            _ => read.next().map(|(_, length, ends, _)| JointRead { ends: ends_of(*ends), length: *length }),
        })
        .collect();
    let mut read = reads.iter();
    let (mut joints, mut left): (Vec<PlacedJoint>, Vec<Read>) = (Vec::with_capacity(placed.len()), Vec::with_capacity(reads.len()));
    for (k, joint) in placed.iter().enumerate() {
        let (of, faces, size) = match joint.0 {
            Placed::Meet(Meet { parts, faces, size }) | Placed::Between(Between { parts, faces, size, .. }) => (parts, faces, size),
            _ => {
                joints.push(*joint);
                continue;
            }
        };
        let Some(own) = read.next() else { return };
        let line = lines.get(k).copied().flatten().filter(|line| own.0 == 1 && straight(line, reach));
        let tips = || lines.iter().enumerate().filter(|(i, _)| *i != k).filter_map(|(_, line)| *line).flat_map(|line| line.ends);
        let runs = line.and_then(|line| outside(parts, [(of[0], faces[0]), (of[1], faces[1])], &line, tips(), reach));
        let (Some(line), Some(runs), Some((angle, _, range))) = (line, runs, joint.2) else {
            joints.push(*joint);
            left.push(own.clone());
            continue;
        };
        for run in &runs {
            let told = Some((angle, Vec3::from(between(run.ends, 0.5)), range));
            joints.push((Placed::Between(Between { parts: of, faces, line: run.ends, size }), joint.1, told));
            left.push((1, run.length, run.ends.map(Vec3::from), run.ends.to_vec()));
        }
        let piece = pieces.iter_mut().filter(|(number, _)| *number == joint.1).flat_map(|(_, each)| each).find(|one| one.ends == line.ends);
        if let (Some(piece), Some(run)) = (piece, runs.first()) {
            *piece = *run;
            pieces.extend(runs.iter().skip(1).map(|&run| (joint.1, vec![run])));
        }
    }
    (*placed, *reads) = (joints, left);
}

/// The stretches of the joint `line` between the faces `on` (part, face) that no part covers, where one
/// of `tips` lies on it between its ends and a stretch beside one is covered; else `None`: all of it.
fn outside(parts: &[&Body], on: [(usize, usize); 2], line: &JointRead, tips: impl Iterator<Item = [f64; 3]>, reach: f64) -> Option<Vec<JointRead>> {
    let [a, b] = line.ends;
    let way = affine::translated_point(b, a.map(|v| -v));
    let at = |s: f64| between(line.ends, s / line.length);
    // how far along the line `p` lies, where it lies on it between its ends
    let place = |p: [f64; 3]| {
        let s = affine::distance_along(a, way, p) / line.length;
        (s > reach && s < line.length - reach && far(at(s), p) <= reach).then_some(s)
    };
    let mut cuts: Vec<f64> = tips.filter_map(place).collect();
    if cuts.is_empty() {
        return None;
    }
    // the covering part comes to an end at a corner of its own
    let edges = parts.iter().flat_map(|part| part.edge_faces_and_points());
    let corners = edges.flat_map(|(_, points)| [points.first().copied(), points.last().copied()]).flatten();
    for s in corners.filter_map(|p| place([p.x, p.y, p.z])) {
        if cuts.iter().all(|cut| (cut - s).abs() > reach) {
            cuts.push(s);
        }
    }
    cuts.extend([0.0, line.length]);
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|b, a| *b - *a <= reach);
    let mut free: Vec<[f64; 2]> = Vec::new();
    let mut covered = false;
    for pair in cuts.windows(2) {
        let [from, to] = pair else { continue };
        if behind(parts, on, at(0.5 * (from + to))) {
            covered = true;
            continue;
        }
        match free.last_mut() {
            Some(last) if last[1] >= *from => last[1] = *to,
            _ => free.push([*from, *to]),
        }
    }
    let runs = free.iter().map(|&[from, to]| JointRead { ends: [at(from), at(to)], length: to - from }).collect();
    (covered && !free.is_empty()).then_some(runs)
}

/// Whether a part fills the corner between the faces `on` at `p` on their joint: a hair off both faces,
/// past what parts that touch stand apart, is inside one.
fn behind(parts: &[&Body], on: [(usize, usize); 2], p: [f64; 3]) -> bool {
    let normal = |(part, face): (usize, usize)| -> Option<[f64; 3]> {
        let n = parts.get(part)?.face_normal_at(face, Vec3::from(p)).ok().flatten()?;
        Some([n.x, n.y, n.z])
    };
    let (Some(n), Some(m)) = (normal(on[0]), normal(on[1])) else { return false };
    let off = Vec3::from(affine::parallelogram_point(p, n, m, 2.0 * TOUCH, 2.0 * TOUCH));
    let holds = |part: &Body| crate::weld_build::box_holds(part, off.into(), 1e-3);
    parts.iter().any(|part| holds(part) && matches!(part.classify_point(off), Ok(PointClass::Inside)))
}
