//! A cubic Bezier chain through points that passes each of them along a given direction, with arms
//! that carry a circular arc.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// Two points nearer than this are one: the piece between them has no length.
const NO_LENGTH: f64 = 1e-9;

/// The control points (three to a piece, and the last point) of the cubic Bezier chain through
/// `points` that passes each of them along its rate (only the rates' directions are read). A piece
/// whose end directions turn by `a` wants arms of its chord over `3 cos^2(a / 4)`, those of a
/// circular arc. Each point has one direction for the pieces both sides of it: where its rate has
/// none, or points back along a piece next to it, that of the two pieces' chords.
///
/// `smooth` gives each point one arm too (the mean of what the two pieces want), so that the
/// chain's rate does not jump there; else each piece keeps its own arms. `None` for fewer than two
/// points, or not as many rates.
#[must_use]
pub fn fair_chain(points: &[Vec3], rates: &[Vec3], smooth: bool) -> Option<Vec<Vec3>> {
    if points.len() < 2 || points.len() != rates.len() {
        return None;
    }
    let pairs = || points.iter().zip(points.iter().skip(1));
    let chords: Vec<Vec3> = pairs().map(|(a, b)| *b - *a).collect();
    // The way each piece runs: none for two points in one place, a piece of no length.
    let ways: Vec<Option<Vec3>> = chords
        .iter()
        .map(|c| {
            if c.len() > NO_LENGTH {
                c.normalized()
            } else {
                None
            }
        })
        .collect();
    let way = |i: Option<usize>| i.and_then(|i| ways.get(i).copied().flatten());
    // The way the chain passes each point.
    let passes: Vec<Option<Vec3>> = (0..points.len())
        .map(|j| {
            let (before, after) = (way(j.checked_sub(1)), way(Some(j)));
            let runs_on = |t: &Vec3| {
                before.is_none_or(|d| t.dot(d) > 0.0) && after.is_none_or(|d| t.dot(d) > 0.0)
            };
            let rate = rates.get(j).and_then(|r| r.normalized()).filter(runs_on);
            rate.or_else(|| match (before, after) {
                (Some(a), Some(b)) => (a + b).normalized().or(Some(b)),
                (a, b) => a.or(b),
            })
        })
        .collect();
    let pass = |j: usize, along: Vec3| passes.get(j).copied().flatten().unwrap_or(along);
    // The arm each piece wants at both its ends.
    let wants: Vec<Option<f64>> = (0..chords.len())
        .map(|i| {
            let along = way(Some(i))?;
            // cos^2(a / 4) from cos(a): two half-angle steps.
            let turn = pass(i, along).dot(pass(i + 1, along)).clamp(-1.0, 1.0);
            let half = (0.5 * (1.0 + turn)).sqrt();
            Some(chords.get(i)?.len() / (3.0 * (0.5 * (1.0 + half)).max(0.25)))
        })
        .collect();
    let want = |i: Option<usize>| i.and_then(|i| wants.get(i).copied().flatten());
    // Each point's arm: no more than twice what the shorter piece wants (two thirds of its
    // chord), past which a piece's two arms would cross.
    let arm = |j: usize| match (want(j.checked_sub(1)), want(Some(j))) {
        (Some(a), Some(b)) => (0.5 * (a + b)).min(2.0 * a.min(b)),
        (a, b) => a.or(b).unwrap_or(0.0),
    };
    let mut ctrl = Vec::with_capacity(3 * chords.len() + 1);
    ctrl.push(*points.first()?);
    for (i, (&p0, &p1)) in pairs().enumerate() {
        let Some(along) = way(Some(i)) else {
            ctrl.extend([p0, p1, p1]);
            continue;
        };
        let own = want(Some(i)).unwrap_or(0.0);
        let (leaves, reaches) = if smooth {
            (arm(i), arm(i + 1))
        } else {
            (own, own)
        };
        ctrl.extend([
            p0 + pass(i, along) * leaves,
            p1 - pass(i + 1, along) * reaches,
            p1,
        ]);
    }
    Some(ctrl)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter of a circle of radius 10 in one piece: its chord is 14.142136, cos^2(22.5
    /// degrees) is 0.853553, so the arms are 14.142136 / 2.560660 = 5.522847 (the known 0.5522847
    /// of the radius).
    #[test]
    fn a_quarter_circle_gets_the_arms_of_its_arc() {
        let (from, to) = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0));
        let ctrl = fair_chain(&[from, to], &[Vec3::Y * 3.0, -Vec3::X], true).unwrap();
        assert_eq!((ctrl.len(), ctrl[0], ctrl[3]), (4, from, to));
        assert!((ctrl[1] - Vec3::new(10.0, 5.522_847, 0.0)).len() < 1e-6);
        assert!((ctrl[2] - Vec3::new(5.522_847, 10.0, 0.0)).len() < 1e-6);
    }

    /// Along a line pieces of 3 and 9 want arms of 1 and 3: the point between them takes 2, their
    /// mean, or each piece keeps its own. A rate that points back gives way to the chords.
    #[test]
    fn a_smooth_chain_has_one_arm_to_a_point() {
        let points = [0.0, 3.0, 12.0].map(|x| Vec3::new(x, 0.0, 0.0));
        let rates = [Vec3::X, -Vec3::X, Vec3::X];
        for (smooth, before, after) in [(true, 1.0, 5.0), (false, 2.0, 6.0)] {
            let ctrl = fair_chain(&points, &rates, smooth).unwrap();
            assert!((ctrl[2].x - before).abs() < 1e-12 && (ctrl[4].x - after).abs() < 1e-12);
        }
        assert!(fair_chain(&points, &rates[..2], true).is_none());
    }
}
