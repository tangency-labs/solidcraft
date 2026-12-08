//! Plain maths on a joint's run: where a piece lies along it, and the way across it.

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

/// The unit direction across `run`, square to it and to `air`; None when the run has no
/// length or runs along `air`.
#[must_use]
pub fn across(run: [[f64; 3]; 2], air: [f64; 3]) -> Option<[f64; 3]> {
    (Vec3::from(run[1]) - Vec3::from(run[0])).cross(Vec3::from(air)).normalized().map(Into::into)
}
