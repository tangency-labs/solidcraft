//! One edge weld over the flush ends of three or more sheets (W396): where a sheet stands beside a
//! joint's line ([`sheet_at`]), and the cap over all of them ([`stack_weld`]).

use std::f64::consts::FRAC_PI_2;

use solidcraft_kernel::{Body, affine, profiles};

use super::{Edge, EdgeAsked, EdgePlate, EdgeRefusal, EdgeSide, MEET, Result, edge_weld_on_as, far_ends, stack_at};
use crate::weld::WeldSettings;
use crate::weld_joints::FoundJoint;
use crate::weld_seam::{SeamPiece, add, scale, sub};
use crate::weld_tolerance::Level;

/// Where `body` stands across the line through `at` along unit `along`, unit `air` out of the ends:
/// its end face there, and from where to where it reaches to the line's left about `air`. `None`
/// where it has no flat end level with the line.
///
/// # Errors
/// The errors of the kernel calls that read the body.
pub(crate) fn sheet_at(body: &Body, at: [f64; 3], along: [f64; 3], air: [f64; 3]) -> Result<Option<(usize, [f64; 2])>> {
    // unit directions with a dot product past this run the same way
    const SAME: f64 = 0.9999;
    let tol = profiles::zone_tolerance()?;
    let s = affine::apply_point(&affine::rotation([0.0; 3], air, FRAC_PI_2)?, along);
    // from beyond the body, wherever it lies
    let b = body.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (b.min.into(), b.max.into());
    let far = 1.0 + (0..3).map(|k| (hi[k] - lo[k]) + ((lo[k] + hi[k]) / 2.0 - at[k]).abs()).sum::<f64>();
    let spans = match stack_at(&[EdgePlate { body, end: 0 }], at, s, air, far, tol, 10.0 * tol) {
        Err(EdgeRefusal::NotAlongside { .. }) => return Ok(None),
        read => read?,
    };
    let Some(&(from, to)) = spans.first() else { return Ok(None) };
    let above = add(add(at, scale(s, (from + to) / 2.0)), scale(air, far));
    let hits = body.face_hits_by_ray(above, scale(air, -1.0))?;
    let Some(top) = hits.first().filter(|h| (h.distance - far).abs() <= MEET) else { return Ok(None) };
    let level = body.face_plane_normal(top.face)?.is_some_and(|m| affine::distance_along([0.0; 3], air, m.value) > SAME);
    Ok(level.then_some((top.face, [from, to])))
}

/// The edge welds over `plates`, three or more side by side in order, along `line`: the middle of a
/// cap [`EdgeAsked::width`] wide. `seams[k]` is the joint between plates `k` and `k + 1`, all of them
/// as long as `line`: the other side's ends are found behind them. The arrow side's weld first, as
/// [`edge_weld_found_as`](super::edge_weld_found_as) gives them. With [`EdgeAsked::melt`] a cap that
/// cannot follow the sheets spans them all.
///
/// # Errors
/// Those of [`edge_weld_found_as`](super::edge_weld_found_as).
pub(crate) fn stack_weld(
    plates: &[EdgePlate],
    seams: &[FoundJoint],
    line: [[f64; 3]; 2],
    asked: &EdgeAsked,
    settings: &WeldSettings,
    level: Level,
) -> Result<Vec<Edge>> {
    let lay = |plates: &[EdgePlate], [start, to]: [[f64; 3]; 2]| {
        let path = [SeamPiece::Line { to }];
        match edge_weld_on_as(plates, start, &path, asked, settings, level) {
            Err(EdgeRefusal::NarrowerThanGap { .. } | EdgeRefusal::JointMoves { .. }) if asked.melt => {
                edge_weld_on_as(plates, start, &path, &EdgeAsked { width: None, melt: false, ..*asked }, settings, level)
            }
            built => built,
        }
    };
    let mut welds = Vec::new();
    if asked.side != EdgeSide::Other {
        welds.push(lay(plates, line)?);
    }
    if asked.side != EdgeSide::Arrow {
        let mut behind: Vec<EdgePlate> = Vec::with_capacity(plates.len());
        let mut back = [0.0; 3];
        for (pair, seam) in plates.windows(2).zip(seams) {
            let ([first, next], by) = far_ends(&[pair[0], pair[1]], seam)?;
            if behind.is_empty() {
                behind.push(first);
                back = scale(seam.air, by);
            }
            behind.push(next);
        }
        welds.push(lay(&behind, line.map(|p| sub(p, back)))?);
    }
    Ok(welds)
}
