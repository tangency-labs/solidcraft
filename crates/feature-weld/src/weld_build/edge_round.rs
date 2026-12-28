//! The picks of an edge weld on round ends (W311, B23-2, B40-5, B40-6): the rounded corners of plates
//! lying one on the other, a disc's rim, a hole through both. Which joint of
//! [`round_joints`](crate::weld_edge::round_joints) a pick names, and which picks name none.

use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface};

use super::{DEFAULT_REACH_MM, FoundJoint, JointKind, Picked, TOUCH, boxes_beyond};
use crate::weld_edge::{free_ends, lies_flat, round_joints};

/// Whether `p` is a curved edge: it runs along no straight joint, however near one lies.
pub(super) fn curved_edge(parts: &[(&str, &Body)], p: &Picked) -> bool {
    p.edge && !matches!(parts[p.part].1.edge_curve_kind(p.index), EdgeCurveKind::Line | EdgeCurveKind::Polyline)
}

/// Whether `p` may lie on a round end: a curved edge, or a round face.
pub(super) fn may_be_round(parts: &[(&str, &Body)], p: &Picked) -> bool {
    curved_edge(parts, p) || (!p.edge && matches!(face_surface(parts[p.part].1, p.index), Some(FaceSurface::Cylinder { .. })))
}

/// Whether joint `j` runs along a face `p` names, itself or beside its edge (`first`: the part found
/// as part 0).
fn beside(j: &FoundJoint, parts: &[(&str, &Body)], p: &Picked, first: usize) -> bool {
    let side = usize::from(p.part != first);
    j.faces.iter().filter(|f| f.part == side).any(|f| {
        if p.edge { parts[p.part].1.topology().edge_face_pair(p.index).is_some_and(|on| on.contains(&(f.face as u32))) } else { f.face == p.index }
    })
}

/// The joint of `rounds` that `p` names: along its own edge, else along the round end it lies on.
pub(super) fn of_pick<'j>(rounds: &'j [FoundJoint], parts: &[(&str, &Body)], p: &Picked, first: usize) -> Option<&'j FoundJoint> {
    rounds
        .iter()
        .filter(|j| may_be_round(parts, p) && beside(j, parts, p, first))
        .max_by_key(|j| p.edge && p.part == first && j.edge.1 == p.index)
}

/// `picked` with the flush joints of `all` that run on from them end to end, where together they close a loop.
/// `None` where they do not, or `picked` closes one already.
pub(super) fn all_round(picked: &[FoundJoint], all: &[FoundJoint]) -> Option<Vec<FoundJoint>> {
    // how many ends of the first `first` joints of `run` no other joint of it meets
    let open = |run: &[FoundJoint], first: usize| {
        let paths: Vec<[[f64; 3]; 2]> = run.iter().map(|j| j.path).collect();
        free_ends(&paths).iter().take(first).flatten().filter(|free| **free).count()
    };
    let mut run = picked.to_vec();
    loop {
        let left = open(&run, run.len());
        if left == 0 {
            return (run.len() > picked.len()).then_some(run);
        }
        let runs_on = |j: &&FoundJoint| {
            let new = j.kind == JointKind::Flush && run.iter().all(|r| r.path != j.path);
            new && open(&[&run[..], std::slice::from_ref(*j)].concat(), run.len()) < left
        };
        let next = all.iter().find(runs_on)?.clone();
        run.push(next);
    }
}

/// How many of `picks` are curved edges no joint of `joints` runs along: left out of the weld.
pub(super) fn left_out(joints: &[FoundJoint], parts: &[(&str, &Body)], picks: &[Picked], first: usize) -> usize {
    picks.iter().filter(|p| curved_edge(parts, p) && !joints.iter().any(|j| beside(j, parts, p, first))).count()
}

/// Whether `p` lies on the flush round ends of its part and another it lies flat on: an edge weld's
/// joint.
pub(super) fn stacked(parts: &[(&str, &Body)], p: &Picked) -> bool {
    let one = parts[p.part].1;
    may_be_round(parts, p)
        && parts.iter().enumerate().filter(|&(o, (_, other))| o != p.part && !boxes_beyond(one, other, TOUCH)).any(|(_, &(_, other))| {
            let pair = [one, other];
            let rounds = round_joints(pair, DEFAULT_REACH_MM).unwrap_or_default();
            of_pick(&rounds, parts, p, p.part).is_some_and(|j| lies_flat(pair, j).unwrap_or(false))
        })
}
