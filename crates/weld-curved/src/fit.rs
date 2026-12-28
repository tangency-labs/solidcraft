//! The bead's curves as the sewing takes them: cubic Bezier chains through points with the
//! rates they are passed at, and the piece of a section a leg runs along on one face.

use solidcraft_geom::prelude::*;
use solidcraft_kernel::EdgeSpec;
use solidcraft_kernel::api::Vec3;

use crate::surf::{Cut, Surf};

/// The most pieces of one chain: the sewing takes 1024, and folds a chain onto a cylinder in at
/// most 1024 pieces with one more break than the chain has pieces, so half of that.
pub(crate) const MOST_PIECES: usize = 512;
/// Above this cosine between a cylinder's axis and a section's normal the section is square to
/// the axis: its cut is a circle about it.
const SQUARE: f64 = 1.0 - 1e-12;
/// A leg's piece on a cylinder starts with pieces this long (radians about the axis).
const LEG_TURN: f64 = 0.05;
/// Two points of a chain nearer than this (mm) are one: the piece between them has no length.
const NO_LENGTH: f64 = 1e-9;

/// The cubic Bezier chain through `points`, a parameter step `h` apart, passed at `rates` (the
/// points' rates with the parameter): each piece is the cubic with those ends and end rates.
/// `None` for fewer than two points or more pieces than a chain holds.
pub(crate) fn chain(points: &[Vec3], rates: &[Vec3], h: f64) -> Option<EdgeSpec> {
    if points.len() < 2 || points.len() != rates.len() || points.len() - 1 > MOST_PIECES {
        return None;
    }
    let arm = h / 3.0;
    let mut ctrl = Vec::with_capacity(3 * (points.len() - 1) + 1);
    ctrl.push(*points.first()?);
    for (p, r) in points.windows(2).zip(rates.windows(2)) {
        let (&[p0, p1], &[r0, r1]) = (p, r) else { return None };
        ctrl.extend([p0 + r0 * arm, p1 - r1 * arm, p1]);
    }
    Some(EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() })
}

/// The cubic Bezier chain through `points` that passes each of them along its rate (only the
/// rates' directions are read), with arms that carry a circular arc: a piece whose end directions
/// turn by `a` wants arms of its chord over `3 cos^2(a / 4)`. Along an arc of a circle that is
/// within the arc's radius times `(a / 90 degrees)^6 / 3700`, so a curve on a cylinder needs a
/// tenth of the pieces a curve fitted to its own parameter does (the first run's ring round a
/// 38 mm post took 362 pieces to stay within 2e-6 mm), and the kernel's uneven or kinked
/// parameter along an edge does not come into it.
///
/// Each point has one direction and one arm for the pieces both sides of it (the mean of what
/// the two want), so the chain's rate does not jump there. Run 2's chains had each piece's own
/// arm either side of a point: where two such chains with different jumps bound one strip of the
/// bead's face, the strip's surface breaks its tangent across the join, and the kernel's check
/// refused ten flat beads for it. Where a rate has no direction, or points back along a piece
/// next to it, the two pieces' chords give the direction.
///
/// `smooth` is for a curve that bounds a strip (a toe, or a curve across the bead's face). A
/// curve that only bounds faces on its part's own surfaces (the root, a leg's point between two
/// of its part's faces) keeps each piece's own arm, which holds a cylinder closest.
pub(crate) fn fair(points: &[Vec3], rates: &[Vec3], smooth: bool) -> Option<EdgeSpec> {
    if points.len() < 2 || points.len() != rates.len() || points.len() - 1 > MOST_PIECES {
        return None;
    }
    let chords: Vec<Vec3> = points.windows(2).map(|w| w[1] - w[0]).collect();
    // The way each piece runs: none for two sections at one point, a piece of no length.
    let ways: Vec<Option<Vec3>> = chords.iter().map(|c| if c.len() > NO_LENGTH { c.normalized() } else { None }).collect();
    let way = |i: Option<usize>| i.and_then(|i| ways.get(i).copied().flatten());
    // The way the chain passes each point.
    let passes: Vec<Option<Vec3>> = (0..points.len())
        .map(|j| {
            let (before, after) = (way(j.checked_sub(1)), way(Some(j)));
            let runs_on = |t: &Vec3| before.is_none_or(|d| t.dot(d) > 0.0) && after.is_none_or(|d| t.dot(d) > 0.0);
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
            let half = (0.5 * (1.0 + pass(i, along).dot(pass(i + 1, along)).clamp(-1.0, 1.0))).sqrt();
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
    for (i, p) in points.windows(2).enumerate() {
        let &[p0, p1] = p else { return None };
        let Some(along) = way(Some(i)) else {
            // Two sections at one point: a piece of no length.
            ctrl.extend([p0, p1, p1]);
            continue;
        };
        let own = want(Some(i)).unwrap_or(0.0);
        let (leaves, reaches) = if smooth { (arm(i), arm(i + 1)) } else { (own, own) };
        ctrl.extend([p0 + pass(i, along) * leaves, p1 - pass(i + 1, along) * reaches, p1]);
    }
    Some(EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() })
}

/// An edge's two ends.
pub(crate) fn ends(edge: &EdgeSpec) -> Option<(Vec3, Vec3)> {
    match edge {
        EdgeSpec::Line { a, b } | EdgeSpec::Arc { a, b, .. } => Some((*a, *b)),
        EdgeSpec::Chain { ctrl, .. } => Some((*ctrl.first()?, *ctrl.last()?)),
        EdgeSpec::Rational(s) => Some((s.start(), s.end())),
    }
}

/// Points along an edge, in order, its ends included: enough to tell which way a loop of such
/// edges turns and how far round a cylinder it reaches.
pub(crate) fn points_of(edge: &EdgeSpec) -> Vec<Vec3> {
    match edge {
        EdgeSpec::Line { a, b } => vec![*a, *b],
        EdgeSpec::Arc { a, b, mid } => vec![*a, *mid, *b],
        EdgeSpec::Chain { ctrl, .. } => ctrl.to_vec(),
        EdgeSpec::Rational(s) => (0..=8).filter_map(|k| s.point(f64::from(k) / 8.0)).collect(),
    }
}

/// How far (mm) a cubic chain leaves `surf` between its pieces' ends: at a quarter, a half and
/// three quarters of each piece. 0 for an edge that is no cubic chain.
pub(crate) fn off_surface(edge: &EdgeSpec, surf: &Surf) -> f64 {
    let EdgeSpec::Chain { degree: 3, ctrl } = edge else { return 0.0 };
    let mut worst = 0.0_f64;
    let mut i = 0;
    while let Some(&[p0, p1, p2, p3]) = ctrl.get(i..i + 4) {
        for u in [0.25, 0.5, 0.75] {
            let v = 1.0 - u;
            let p = p0 * (v * v * v) + p1 * (3.0 * v * v * u) + p2 * (3.0 * v * u * u) + p3 * (u * u * u);
            worst = worst.max(surf.off(p).abs());
        }
        i += 3;
    }
    worst
}

/// The piece of the section through `on` square to `tan` that runs on `surf` from `from` to `to`
/// (two points of both): a line on a plane or along a cylinder's ruling, an arc of a circle
/// where the section is square to the cylinder's axis, else a chain along the ellipse, within
/// `tol` of the cylinder.
pub(crate) fn leg_edge(surf: &Surf, on: Vec3, tan: Vec3, from: Vec3, to: Vec3, tol: f64) -> Option<EdgeSpec> {
    let cut = surf.cut(from, on, tan, to - from)?;
    let Cut::Turn { c, .. } = cut else { return Some(EdgeSpec::Line { a: from, b: to }) };
    let s = cut.travel_to(to)?;
    if !(s > 0.0) {
        return None;
    }
    if c.abs() > SQUARE {
        return Some(EdgeSpec::Arc { a: from, b: to, mid: cut.at(0.5 * s) });
    }
    let mut pieces = ((s / LEG_TURN).ceil() as usize).clamp(1, MOST_PIECES);
    loop {
        let h = s / pieces as f64;
        let mut points: Vec<Vec3> = (0..=pieces).map(|i| cut.at(h * i as f64)).collect();
        let rates: Vec<Vec3> = (0..=pieces).map(|i| cut.rate(h * i as f64)).collect();
        *points.first_mut()? = from;
        *points.last_mut()? = to;
        let edge = chain(&points, &rates, h)?;
        if off_surface(&edge, surf) <= tol || 2 * pieces > MOST_PIECES {
            return Some(edge);
        }
        pieces *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// A quarter of a circle of radius 19 in 24 pieces stays within a micrometre of its cylinder.
    #[test]
    fn a_chain_round_a_cylinder_stays_on_it() {
        let surf = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 19.0, out: 1.0 };
        let h = std::f64::consts::FRAC_PI_2 / 24.0;
        let at = |i: usize| {
            let (s, c) = (h * i as f64).det_sin_cos();
            (Vec3::new(19.0 * c, 19.0 * s, 0.0), Vec3::new(-19.0 * s, 19.0 * c, 0.0))
        };
        let (points, rates): (Vec<Vec3>, Vec<Vec3>) = (0..=24).map(at).unzip();
        let edge = chain(&points, &rates, h).unwrap();
        let EdgeSpec::Chain { ctrl, .. } = &edge else { panic!() };
        assert_eq!(ctrl.len(), 73);
        let off = off_surface(&edge, &surf);
        assert!(off > 1e-8 && off < 1e-6, "{off}");
        assert_eq!(ends(&edge), Some((points[0], points[24])));
    }

    /// With arms that carry a circular arc, 4 pieces a quarter turn do what 24 do above, whatever
    /// the rates' lengths; a rate with no direction takes its piece's chord.
    #[test]
    fn a_fair_chain_holds_a_circle_in_a_sixth_of_the_pieces() {
        let surf = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 19.0, out: 1.0 };
        let h = std::f64::consts::FRAC_PI_2 / 4.0;
        let at = |i: usize| {
            let (s, c) = (h * i as f64).det_sin_cos();
            (Vec3::new(19.0 * c, 19.0 * s, 0.0), Vec3::new(-s, c, 0.0) * (0.3 + i as f64))
        };
        let (points, mut rates): (Vec<Vec3>, Vec<Vec3>) = (0..=4).map(at).unzip();
        let edge = fair(&points, &rates, true).unwrap();
        let off = off_surface(&edge, &surf);
        assert!(off > 1e-8 && off < 2e-6, "{off}");
        assert_eq!(ends(&edge), Some((points[0], points[4])));
        // Evenly spaced round a circle, one arm to a point is each piece's own arm.
        let (EdgeSpec::Chain { ctrl: one, .. }, Some(EdgeSpec::Chain { ctrl: own, .. })) = (&edge, fair(&points, &rates, false)) else { panic!() };
        assert!(one.len() == own.len() && one.iter().zip(own.iter()).all(|(p, q)| (*p - *q).len() < 1e-12));
        rates[0] = Vec3::ZERO;
        let loose = off_surface(&fair(&points, &rates, true).unwrap(), &surf);
        assert!(loose > off && loose < 0.5, "{loose}");
        // Two sections at one point make a piece of no length, not a fault.
        let twice = [points[0], points[0], points[1]];
        let EdgeSpec::Chain { ctrl, .. } = fair(&twice, &rates[..3], true).unwrap() else { panic!() };
        assert_eq!((ctrl.len(), ctrl[1], ctrl[3]), (7, points[0], points[0]));
        // Unevenly spaced, a smooth chain leaves each point as fast as it reaches it (the arms
        // either side are one length); each piece's own arms do not.
        let uneven: Vec<Vec3> = [0.0_f64, 0.1, 0.4, 0.5].iter().map(|a| Vec3::new(19.0 * a.det_cos(), 19.0 * a.det_sin(), 0.0)).collect();
        let turning: Vec<Vec3> = [0.0_f64, 0.1, 0.4, 0.5].iter().map(|a| Vec3::new(-a.det_sin(), a.det_cos(), 0.0)).collect();
        let jump = |smooth: bool| {
            let EdgeSpec::Chain { ctrl, .. } = fair(&uneven, &turning, smooth).unwrap() else { panic!() };
            ((ctrl[3] - ctrl[2]).len() - (ctrl[4] - ctrl[3]).len()).abs()
        };
        assert!(jump(true) < 1e-12 && jump(false) > 0.5, "{} {}", jump(true), jump(false));
    }

    /// A leg's piece on a leaning section of a cylinder is a chain on the cylinder and in the
    /// section; square to the axis it is an arc, along the axis a line.
    #[test]
    fn a_leg_edge_takes_the_form_of_its_section() {
        let surf = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 19.0, out: 1.0 };
        let from = Vec3::new(19.0, 0.0, 3.0);
        let lean = Vec3::new(0.0, 0.6, 0.8);
        let cut = surf.cut(from, from, lean, Vec3::Y).unwrap();
        let to = cut.at(0.3);
        let edge = leg_edge(&surf, from, lean, from, to, 1e-7).unwrap();
        let EdgeSpec::Chain { ctrl, .. } = &edge else { panic!("{edge:?}") };
        assert!(off_surface(&edge, &surf) <= 1e-7);
        assert!(ctrl.iter().all(|p| (*p - from).dot(lean).abs() < 1e-9));
        assert_eq!(ends(&edge), Some((from, to)));
        let level = Vec3::new(19.0 * 0.2_f64.det_cos(), 19.0 * 0.2_f64.det_sin(), 3.0);
        assert!(matches!(leg_edge(&surf, from, Vec3::Z, from, level, 1e-7), Some(EdgeSpec::Arc { .. })));
        let up = Vec3::new(19.0, 0.0, 7.0);
        assert!(matches!(leg_edge(&surf, from, Vec3::Y, from, up, 1e-7), Some(EdgeSpec::Line { .. })));
    }
}
