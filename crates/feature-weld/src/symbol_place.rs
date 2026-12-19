//! Where a weld symbol's arrow and elbow sit on its weld's joint (T309, #18275): plain numbers.
//! crates/doc finds the joint and saves the user's place; this works out the points from them.
//!
//! The joint is a run (its two ends, the same point twice for a spot) and a unit direction toward
//! the side the leader comes from. The elbow's offset is in the joint's own frame
//! ([`frame`]): along the run, toward that side, across both, so it turns with the parts.

use solidcraft_kernel::affine::{directed_unit, distance_along};
use solidcraft_math::Vec3;
use solidcraft_math::prelude::*;

/// `side` scaled to length one, when it is finite and has a length.
pub fn unit_side(side: [f64; 3]) -> Option<[f64; 3]> {
    let v = Vec3::from(side);
    let n = v.len();
    (n.is_finite() && n > 1e-12).then(|| (v / n).into())
}

/// Whether a run's ends and the step from one to the other are all finite: [`frame`] and [`at`]
/// keep finite results for such a run.
pub fn finite_run(run: [[f64; 3]; 2]) -> bool {
    let d = Vec3::from(run[1]) - Vec3::from(run[0]);
    run.iter().flatten().all(|v| v.is_finite()) && [d.x, d.y, d.z].iter().all(|v| v.is_finite())
}

/// The length of `v`.
pub fn length(v: [f64; 3]) -> f64 {
    Vec3::from(v).len()
}

/// The joint's frame for a unit `side`: along the run, toward the side, across both (right-handed,
/// unit). A point, or a run along its side, takes the design axis least along the side as its
/// "along".
pub fn frame(run: [[f64; 3]; 2], side: [f64; 3]) -> [[f64; 3]; 3] {
    let s = Vec3::from(side);
    let d = Vec3::from(run[1]) - Vec3::from(run[0]);
    let mut u = d - s * d.dot(s);
    if u.len() <= 1e-9 * (1.0 + d.len()) {
        let axis = (0..3).min_by(|&a, &b| side[a].abs().total_cmp(&side[b].abs())).unwrap_or(0);
        let mut e = [0.0; 3];
        e[axis] = 1.0;
        let e = Vec3::from(e);
        u = e - s * e.dot(s);
    }
    let u = u.normalized().unwrap_or(Vec3::from([1.0, 0.0, 0.0]));
    [u.into(), side, u.cross(s).into()]
}

/// The point `t` (0..=1, clamped; not finite: the middle) along the run. Taken as a weighted sum
/// of the ends, so `t` 0 and 1 give the ends exactly, however far out they are.
pub fn at(run: [[f64; 3]; 2], t: f64) -> [f64; 3] {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.5 };
    (Vec3::from(run[0]) * (1.0 - t) + Vec3::from(run[1]) * t).into()
}

/// Where the elbow sits: `offset` from `arrow` in the joint's frame.
pub fn elbow(run: [[f64; 3]; 2], side: [f64; 3], arrow: [f64; 3], offset: [f64; 3]) -> [f64; 3] {
    let [u, s, w] = frame(run, side).map(Vec3::from);
    (Vec3::from(arrow) + u * offset[0] + s * offset[1] + w * offset[2]).into()
}

/// How much of the leader's side must lie across a view, as a part of its length, for the way the
/// leader comes in to decide which side of the joint the arrow is on ([`across`]).
pub const SIDE_ACROSS_VIEW: f64 = 0.2;

/// How square to the leader's side a leader may come in and still decide it, as the cosine of the
/// angle between them on the view: a leader along the joint reaches neither side.
pub const LEADER_DECIDES: f64 = 0.05;

/// Whether an arrow that reaches a joint whose leader comes from unit `side` is on the joint's
/// other side, as a view sees it (ISO 2553:2019 4.7.2.1: the arrow side is the side of the joint
/// the arrow is on). `leader` is the way from the arrow to the elbow, in the design's frame and in
/// the view's plane; `toward_viewer` the way the view faces, toward whoever looks at it.
///
/// Where `side` lies across the view, the leader decides: from `side`'s half, the arrow side; from
/// the other half, across. Where the view looks along `side`, or the leader comes in along the
/// joint, the way the view faces decides: a view facing `side` is on its side.
pub fn across(side: [f64; 3], leader: [f64; 3], toward_viewer: [f64; 3]) -> bool {
    let Some(n) = directed_unit(toward_viewer) else { return false };
    // A direction as the view sees it: its part along the way the view faces taken out.
    let flat = |v: [f64; 3]| Vec3::from(v) - Vec3::from(n) * distance_along([0.0; 3], n, v);
    let in_view = flat(side);
    if in_view.len() > SIDE_ACROSS_VIEW
        && let (Some(on), Some(l)) = (directed_unit(in_view.into()), directed_unit(flat(leader).into()))
    {
        let cos = distance_along([0.0; 3], on, l);
        if cos.abs() > LEADER_DECIDES {
            return cos < 0.0;
        }
    }
    distance_along([0.0; 3], n, side) < 0.0
}

#[cfg(test)]
#[path = "symbol_place_tests.rs"]
mod tests;
