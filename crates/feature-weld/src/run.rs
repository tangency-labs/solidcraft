//! Plain maths on a joint's run: where a piece lies along it, the piece between two fractions of
//! it, the way across it, and the points beside its middle a face pick is looked for at.

use cad_values::Vec3;
use solidcraft_math::prelude::*;

/// Where `piece`'s ends lie along `run`, as fractions of its length from its start; None when it
/// is the whole run (within `tol`), or the run has no length.
pub fn fractions(run: [[f64; 3]; 2], piece: [[f64; 3]; 2], tol: f64) -> Option<[f64; 2]> {
    let start = Vec3::from(run[0]);
    let d = Vec3::from(run[1]) - start;
    let len2 = d.len2();
    if !(len2.is_finite() && len2 > 0.0) {
        return None;
    }
    let t = |p: [f64; 3]| ((Vec3::from(p) - start).dot(d) / len2).clamp(0.0, 1.0);
    let (s, e) = (t(piece[0]), t(piece[1]));
    let [s, e] = if s <= e { [s, e] } else { [e, s] };
    let slack = tol / len2.sqrt();
    (s > slack || e < 1.0 - slack).then_some([s, e]).filter(|[s, e]| s < e)
}

/// The piece of `run` from fraction `s` to fraction `e` of its length, and the gap at its two ends,
/// read straight along `gap` (the gap at the run's two ends).
#[must_use]
pub fn cut(run: [[f64; 3]; 2], gap: [f64; 2], [s, e]: [f64; 2]) -> ([[f64; 3]; 2], [f64; 2]) {
    let [a, b]: [Vec3; 2] = run.map(Vec3::from);
    let at = |t: f64| gap[0] + t * (gap[1] - gap[0]);
    ([a.lerp(b, s).into(), a.lerp(b, e).into()], [at(s), at(e)])
}

/// The points a pick on a face beside `run` is looked for at, and how far off the run they lie:
/// the run's middle, then, where there is a way [`across`] it (square to it and to `air`), the
/// points that far to either side of the middle. How far is half the size of the gap at the two
/// ends added (`gap`, the gap at the run's ends).
#[must_use]
pub fn beside(run: [[f64; 3]; 2], gap: [f64; 2], air: [f64; 3]) -> (Vec<[f64; 3]>, f64) {
    let [a, b]: [Vec3; 2] = run.map(Vec3::from);
    let middle = a.lerp(b, 0.5);
    let off = 0.5 * (gap[0] + gap[1]).abs();
    let mut tries = vec![middle];
    if let Some(side) = across(run, air).map(Vec3::from) {
        tries.extend([middle + side * off, middle - side * off]);
    }
    (tries.into_iter().map(Into::into).collect(), off)
}

/// An inside corner's `run` moved into the corner's open space, `reach` off both faces of a square
/// corner (`reach` × √2 along the unit `air`), where a part closing the corner would be found; with
/// `back`, a run so moved put back on the corner.
#[must_use]
pub fn off_corner(run: [[f64; 3]; 2], air: [f64; 3], reach: f64, back: bool) -> [[f64; 3]; 2] {
    let by = Vec3::from(air) * (reach * std::f64::consts::SQRT_2 * if back { -1.0 } else { 1.0 });
    run.map(|p| (Vec3::from(p) + by).into())
}

/// The unit direction across `run`, square to it and to `air`; None when the run has no
/// length or runs along `air`.
#[must_use]
pub fn across(run: [[f64; 3]; 2], air: [f64; 3]) -> Option<[f64; 3]> {
    (Vec3::from(run[1]) - Vec3::from(run[0])).cross(Vec3::from(air)).normalized().map(Into::into)
}
