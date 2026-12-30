//! A joint in several stretches on one straight line, an opening between each two (a notch, a slot or a
//! mouse hole, #24180 W19): one path, openings and all. Lengths are laid along it and then cut to the
//! stretches (B14-6), so the bead stops at an opening and restarts past it, as a whole weld's does.

use solidcraft_kernel::affine;
use solidcraft_kernel::bead::{self, Chain, JointRead};
use solidcraft_kernel::points::point_distance;

use super::{FilletNotice, FilletRefusal, Result};
use crate::weld_build::TOUCH;
use crate::weld_joints::FoundJoint;

/// The refusal of lengths that all lie over an opening.
const OVER_OPENING: FilletRefusal = FilletRefusal::Invalid(
    "no length of the weld lies on its joint, each lies over an opening in it (a hole, cope or notch): move the weld's start, or make it longer",
);

pub(super) fn far(p: [f64; 3], q: [f64; 3]) -> f64 {
    point_distance(p, q).map_or(f64::INFINITY, |d| d.value)
}

/// The place `t` (0 to 1) of the way from `a` to `b`.
pub(super) fn between([a, b]: [[f64; 3]; 2], t: f64) -> [f64; 3] {
    affine::parallelogram_point(a, affine::translated_point(b, a.map(|v| -v)), [0.0; 3], t, 0.0)
}

pub(super) fn straight(piece: &JointRead, reach: f64) -> bool {
    (far(piece.ends[0], piece.ends[1]) - piece.length).abs() <= reach
}

/// Which of `pieces` lie straight on the line through `line`, in order along it, each with whether it
/// runs against it.
fn along(pieces: &[JointRead], line: [[f64; 3]; 2], reach: f64) -> Vec<(usize, bool)> {
    let [a, b] = line;
    let way = affine::translated_point(b, a.map(|v| -v));
    let whole = affine::distance_along(a, way, b);
    if whole <= 0.0 {
        return Vec::new();
    }
    let mut found: Vec<(f64, usize, bool)> = Vec::new();
    for (i, piece) in pieces.iter().enumerate().filter(|(_, piece)| straight(piece, reach)) {
        let at = piece.ends.map(|p| affine::distance_along(a, way, p) / whole);
        if piece.ends.iter().zip(at).all(|(&p, t)| far(between(line, t), p) <= TOUCH) {
            found.push((at[0].min(at[1]), i, at[1] < at[0]));
        }
    }
    found.sort_by(|x, y| x.0.total_cmp(&y.0));
    found.into_iter().map(|(_, i, back)| (i, back)).collect()
}

/// `piece` the way the line runs that it runs against (`back`).
fn turned(piece: &JointRead, back: bool) -> JointRead {
    let [a, b] = piece.ends;
    JointRead { ends: if back { [b, a] } else { [a, b] }, length: piece.length }
}

/// The pieces `group` ([`along`]) and the openings between them as one run: its two ends and its length.
fn hull(pieces: &[JointRead], group: &[(usize, bool)]) -> Option<([[f64; 3]; 2], f64)> {
    let one = |&(i, back): &(usize, bool)| pieces.get(i).map(|piece| turned(piece, back).ends);
    let ends = [one(group.first()?)?[0], one(group.last()?)?[1]];
    Some((ends, far(ends[0], ends[1])))
}

/// `spans`, fractions of the run over the pieces `group` and their openings, on each piece as fractions
/// of it from its own start.
fn shared(pieces: &[JointRead], group: &[(usize, bool)], spans: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    // the pieces and the openings between them, in turn, as joints end to end
    let (mut lengths, mut order) = (Vec::new(), Vec::new());
    let mut last: Option<[f64; 3]> = None;
    for &(i, back) in group {
        let Some(piece) = pieces.get(i) else { continue };
        let [from, to] = turned(piece, back).ends;
        if let Some(last) = last {
            order.push((lengths.len(), false));
            lengths.push(far(last, from));
        }
        order.push((lengths.len(), back));
        lengths.push(piece.length);
        last = Some(to);
    }
    let ends = hull(pieces, group).map_or([[0.0; 3]; 2], |(ends, _)| ends);
    let chain = Chain { order, length: lengths.iter().sum(), ends };
    bead::chain_stretches(&chain, &lengths, spans).into_iter().step_by(2).map(Option::unwrap_or_default).collect()
}

/// [`shared`] for pieces in order along their line and running its way ([`on_line`], [`runs`]).
pub(crate) fn cut(pieces: &[JointRead], spans: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    let group: Vec<(usize, bool)> = (0..pieces.len()).map(|i| (i, false)).collect();
    shared(pieces, &group, spans)
}

/// What the user is told where openings leave `laid` (its pieces) of the `asked` mm of lengths on joint
/// `joint`: nothing where no opening cuts one of them.
///
/// # Errors
/// [`FilletRefusal::Invalid`] where they leave none.
pub(crate) fn told(joint: usize, asked: f64, laid: &[JointRead]) -> Result<Option<FilletNotice>> {
    if laid.is_empty() {
        return Err(OVER_OPENING);
    }
    let (stretches, length) = bead::stretches(laid, TOUCH);
    Ok((asked - length > TOUCH).then_some(FilletNotice::StopsAtGap { joint, stretches, length }))
}

/// What the user is told of joint `joint` welded whole on its stretches `runs`, an opening between them.
pub(crate) fn stop(joint: usize, runs: &[JointRead]) -> Option<FilletNotice> {
    let (stretches, length) = bead::stretches(runs, TOUCH);
    (stretches > 1).then_some(FilletNotice::StopsAtGap { joint, stretches, length })
}

/// The runs of found joints.
pub(crate) fn runs(joints: &[FoundJoint]) -> Vec<JointRead> {
    joints.iter().map(|joint| JointRead { ends: joint.path, length: far(joint.path[0], joint.path[1]) }).collect()
}

/// The stretches of joint `one` among the `joints` found between two parts: those between its two faces
/// on its line, in order along it and running its way. The joint alone where no opening cuts it.
pub(crate) fn mates(joints: &[FoundJoint], one: &FoundJoint) -> Vec<FoundJoint> {
    let same: Vec<FoundJoint> =
        joints.iter().filter(|j| j.arc.is_none() && one.arc.is_none() && j.kind == one.kind && j.faces == one.faces).cloned().collect();
    let found = in_line(&same, one);
    if found.is_empty() { vec![one.clone()] } else { found }
}

/// Those of `joints` that lie on the line of `one`, in order along it, each the way that runs.
pub(crate) fn in_line(joints: &[FoundJoint], one: &FoundJoint) -> Vec<FoundJoint> {
    along(&runs(joints), one.path, TOUCH)
        .into_iter()
        .filter_map(|(i, back)| {
            let joint = joints.get(i)?.clone();
            let ([a, b], [g, h]) = (joint.path, joint.gap);
            Some(if back { FoundJoint { path: [b, a], gap: [h, g], ..joint } } else { joint })
        })
        .collect()
}
