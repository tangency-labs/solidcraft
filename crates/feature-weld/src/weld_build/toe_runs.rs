//! How far a fillet's blended toes run out over its parts: as far as asked where that fits, else the
//! most that does, each toe on its own. A toe at the end of its part (a lap's, at the top edge of the
//! upper sheet) has nothing beside it to run out on and stays sharp.

use std::f64::consts::TAU;

use cad_geom::blended_curve;
use cad_geom::profile::Seg2Geom as _;
use cad_geom::vec_geom::Vec2Geom as _;
use solidcraft_kernel::api::{Loop2, Region2, Seg2, Vec2};

use super::WeldNotice;

/// How far each of a fillet's two toes runs out; `None`: left sharp.
pub(crate) type RunOuts = [Option<f64>; 2];

/// The longest run-out that `holds`: `asked`, else in whole tenths of a mm below it.
pub(crate) fn longest(asked: f64, holds: impl Fn(f64) -> bool) -> Option<f64> {
    if holds(asked) {
        return Some(asked);
    }
    let tenths = |n: u32| f64::from(n) / 10.0;
    let (mut good, mut bad) = (0, (asked * 10.0).ceil().clamp(0.0, 1e6) as u32);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if holds(tenths(middle)) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    (good > 0).then(|| tenths(good))
}

/// The run-outs of a fillet asked to run out `asked`: no longer than its face takes (`section`: the
/// weld's section with both toes run out that far) and than each toe's part reaches beside it (`room`).
/// `None` where neither toe can run out.
pub(crate) fn fitted(asked: f64, section: impl Fn(Option<f64>) -> Option<Region2>, room: [&dyn Fn(f64) -> bool; 2]) -> Option<RunOuts> {
    let most = longest(asked, |run| section(Some(run)).is_some())?;
    let runs = room.map(|holds| longest(most, holds));
    runs.iter().any(Option::is_some).then_some(runs)
}

/// The section between `toes` with each run out as `runs` says, put together from the sections `whole`
/// gives with both toes run out alike.
pub(crate) fn section(toes: [Vec2; 2], runs: RunOuts, whole: impl Fn(Option<f64>) -> Option<Region2>) -> Option<Region2> {
    if runs[0] == runs[1] {
        return whole(runs[0]);
    }
    let at = |p: Vec2, q: Vec2| p.dist(q) <= 1e-6;
    let sharp = whole(None)?.outer.segs;
    let joins = |s: &Seg2, [p, q]: [Vec2; 2]| at(s.start(), p) && at(s.end(), q);
    let k = sharp.iter().position(|s| joins(s, toes) || joins(s, [toes[1], toes[0]]))?;
    let face = sharp[k];
    let [leaves, comes] = if at(face.start(), toes[0]) { runs } else { [runs[1], runs[0]] };
    // the pieces from the toe the face starts at to where it takes over, and the face after them
    let before = match leaves {
        Some(run) => {
            let segs = whole(Some(run))?.outer.segs;
            let i = segs.iter().position(|s| at(s.start(), face.start()))?;
            let next = |by: usize| segs[(i + by) % segs.len()];
            Some(([next(0), next(1)], next(2)))
        }
        None => None,
    };
    let after = match comes {
        Some(run) => {
            let segs = whole(Some(run))?.outer.segs;
            let i = segs.iter().position(|s| at(s.end(), face.end()))? + segs.len();
            let back = |by: usize| segs[(i - by) % segs.len()];
            Some(([back(1), back(0)], back(2)))
        }
        None => None,
    };
    let middle = between(face, before.map(|(_, m)| m), after.map(|(_, m)| m))?;
    let mut segs = sharp[k + 1..].to_vec();
    segs.extend(&sharp[..k]);
    segs.extend(before.into_iter().flat_map(|(pieces, _)| pieces));
    segs.push(middle);
    segs.extend(after.into_iter().flat_map(|(pieces, _)| pieces));
    Some(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
}

/// The face `face` from where `first` starts to where `last` ends, both pieces of it; `None`: from or to
/// its own end.
fn between(face: Seg2, first: Option<Seg2>, last: Option<Seg2>) -> Option<Seg2> {
    match face {
        Seg2::Line { a, b } => Some(Seg2::Line { a: first.map_or(a, |s| s.start()), b: last.map_or(b, |s| s.end()) }),
        Seg2::Arc { center, radius, start, sweep } => {
            let angles = |s: Seg2| if let Seg2::Arc { start, sweep, .. } = s { Some([start, start + sweep]) } else { None };
            let from = first.map_or(Some(start), |s| Some(angles(s)?[0]))?;
            let to = last.map_or(Some(start + sweep), |s| Some(angles(s)?[1]))?;
            let turn = (to - from).rem_euclid(TAU);
            Some(Seg2::Arc { center, radius, start: from, sweep: if sweep > 0.0 { turn } else { turn - TAU } })
        }
        _ => None,
    }
}

/// Lays one curve over `region` in the place of its face between the groove's edges `toes`, the left and the right one: from
/// `out` on the right part's skin to `out` on the left one's, along each skin there. `None` where the skins do not turn
/// towards each other, or the face is not one piece from edge to edge.
pub(crate) fn laid_over(region: &mut Region2, toes: [Vec2; 2], out: [Vec2; 2], tol: f64) -> Option<()> {
    let ([left, right], [a, b]) = (toes, out);
    let over = blended_curve::curve((b, right - b), (a, a - left))?;
    let segs = &mut region.outer.segs;
    // (counter-clockwise: the face runs from the right edge to the left one)
    let (at, from, to) = segs.iter().enumerate().find_map(|(i, s)| {
        let (from, to) = (s.start(), s.end());
        (from.dist(right) <= tol && to.dist(left) <= tol).then_some((i, from, to))
    })?;
    drop(segs.splice(at..=at, [Seg2::Line { a: from, b }, over, Seg2::Line { a, b: to }]));
    Some(())
}

/// What is told of toes run out `runs` where `asked` was asked; `None` where both are as asked.
pub(crate) fn told(asked: f64, runs: RunOuts) -> Option<WeldNotice> {
    let text = match runs {
        [Some(a), Some(b)] if a == asked && b == asked => return None,
        [Some(a), Some(b)] if a == b => format!("Blended toes: they run out {a:.2} mm, not {asked:.2} mm, the most that fits on this weld."),
        [Some(a), Some(b)] => {
            format!("Blended toes: they run out {a:.2} mm and {b:.2} mm where {asked:.2} mm was asked, the most that fits on each part.")
        }
        [Some(one), None] | [None, Some(one)] => {
            let less = if one < asked { format!(", {one:.2} mm, not {asked:.2} mm, the most that fits") } else { String::new() };
            format!(
                "Blended toes: one toe ends at the edge of its part, with no face beside it to run out on, and stays sharp. The other runs out{less}."
            )
        }
        [None, None] => return None,
    };
    Some(WeldNotice::Curved(text))
}
