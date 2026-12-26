//! Boxes proved to hold a curve or a surface from the numbers that define it, with nothing
//! evaluated and no extremum solved. Each `hold_*` grows a box, or returns `None` for a number
//! that is not finite or data the proof does not cover; the box is then not to be used.
//!
//! The proofs are in exact arithmetic: the rounding of whatever the box is compared with is the
//! caller's to allow for ([`slack`]).

use cad_values::Vec3;

use crate::Aabb3;

/// Grows `b` by `p`.
#[must_use]
pub fn hold_point(b: &mut Aabb3, p: Vec3) -> Option<()> {
    if !p.is_finite() {
        return None;
    }
    b.add(p);
    Some(())
}

/// Grows `b` by the box `held`; `None` for an empty one.
#[must_use]
pub fn hold_box(b: &mut Aabb3, held: &Aabb3) -> Option<()> {
    if held.is_empty() {
        return None;
    }
    hold_point(b, held.min)?;
    hold_point(b, held.max)
}

/// Grows `b` by the ball of `radius` about `center`.
#[must_use]
pub fn hold_ball(b: &mut Aabb3, center: Vec3, radius: f64) -> Option<()> {
    let r = radius.abs();
    let reach = Vec3::new(r, r, r);
    hold_point(b, center - reach)?;
    hold_point(b, center + reach)
}

/// Grows `b` by the torus about `center`, its axis any way round: it lies in the ball whose radius
/// is the sum of its two radii.
#[must_use]
pub fn hold_torus(b: &mut Aabb3, center: Vec3, major: f64, minor: f64) -> Option<()> {
    hold_ball(b, center, major.abs() + minor.abs())
}

/// Grows `b` by the line `start + (end - start) t` for `t` from `lo` to `hi`: each coordinate runs
/// between its values at the two.
#[must_use]
pub fn hold_line(b: &mut Aabb3, [start, end]: [Vec3; 2], lo: f64, hi: f64) -> Option<()> {
    let d = end - start;
    hold_point(b, start + d * lo)?;
    hold_point(b, start + d * hi)
}

/// Grows `b` by the conic `center + r0 cos t x + r1 sin t y`: coordinate `i` is within
/// `|x_i| |r0| + |y_i| |r1|` of the centre's, and within `max(|r0|, |r1|)` once `x` and `y` are
/// orthonormal (a rigid move makes them so); the box takes the larger of the two.
#[must_use]
pub fn hold_conic(
    b: &mut Aabb3,
    center: Vec3,
    [x, y]: [Vec3; 2],
    [r0, r1]: [f64; 2],
) -> Option<()> {
    if !(x.is_finite() && y.is_finite() && r0.is_finite() && r1.is_finite()) {
        return None;
    }
    let (r0, r1) = (r0.abs(), r1.abs());
    let round = r0.max(r1);
    let half = |x: f64, y: f64| (x.abs() * r0 + y.abs() * r1).max(round);
    let reach = Vec3::new(half(x.x, y.x), half(x.y, y.y), half(x.z, y.z));
    hold_point(b, center - reach)?;
    hold_point(b, center + reach)
}

/// Grows `b` by homogeneous control points `[x w, y w, z w, w]`. Where the basis functions are
/// at least zero and sum to one ([`within_domain`]) and every weight is above zero, each point of
/// the spline is a convex combination of them; `None` for a weight that is not.
#[must_use]
pub fn hold_weighted<'a>(
    b: &mut Aabb3,
    points: impl IntoIterator<Item = &'a [f64; 4]>,
) -> Option<()> {
    points.into_iter().try_for_each(|&[x, y, z, w]| {
        if !(w > 0.0 && w.is_finite()) {
            return None;
        }
        hold_point(b, Vec3::new(x / w, y / w, z / w))
    })
}

/// `Some` when `[lo, hi]` lies within the domain `[knots[p], knots[n]]` of a spline with `n`
/// control points, its degree `p` at least 1 and its knots finite and not decreasing: there the
/// basis functions are at least zero and sum to one. Past the domain the spline continues as its
/// end span's polynomial, which its control points do not hold.
#[must_use]
pub fn within_domain(knots: &[f64], n: usize, lo: f64, hi: f64) -> Option<()> {
    let p = knots
        .len()
        .checked_sub(n.checked_add(1)?)
        .filter(|&p| p >= 1)?;
    let rising = knots.iter().all(|k| k.is_finite())
        && knots.windows(2).all(|w| matches!(w, [a, b] if a <= b));
    (rising && *knots.get(p)? <= lo && hi <= *knots.get(n)?).then_some(())
}

/// How far past `b`, the box of a body's exact curves and surfaces, the body may be measured to
/// stand, `tolerance` being the largest of it, its edges and its vertices: four times that (a
/// face is trimmed by curves in its own parameters, which lie within its edges' tolerance of the
/// edges), and a millionth of the box's reach from the origin and of its size, for the rounding
/// of the extrema and of a move.
#[must_use]
pub fn slack(b: &Aabb3, tolerance: f64) -> f64 {
    let mut origin = Aabb3::EMPTY;
    origin.add(Vec3::ZERO);
    4.0 * tolerance.max(0.0) + 1e-6 * (1.0 + b.union(&origin).diagonal())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conic_is_held_on_a_tilted_frame() {
        let (center, axes, radii) = (
            Vec3::new(1.0, -2.0, 3.0),
            [Vec3::new(0.6, 0.8, 0.0), Vec3::new(0.0, 0.0, 1.0)],
            [5.0, -2.0],
        );
        let mut b = Aabb3::EMPTY;
        hold_conic(&mut b, center, axes, radii).unwrap();
        for i in 0..64 {
            let (s, c) = crate::det::sin_cos(f64::from(i) * 0.1);
            let p = center + axes[0] * (radii[0] * c) + axes[1] * (radii[1] * s);
            assert!(b.contains(p), "{p:?} in {b:?}");
        }
        assert_eq!(hold_conic(&mut b, center, axes, [f64::NAN, 1.0]), None);
    }

    #[test]
    fn a_weighted_point_is_divided_and_a_weight_not_above_zero_refused() {
        let mut b = Aabb3::EMPTY;
        hold_weighted(&mut b, &[[2.0, 4.0, 6.0, 2.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
        assert_eq!((b.min, b.max), (Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)));
        for w in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(hold_weighted(&mut b, &[[1.0, 1.0, 1.0, w]]), None, "{w}");
        }
    }

    #[test]
    fn a_span_is_proved_only_within_a_splines_domain() {
        let knots = [0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0];
        assert_eq!(within_domain(&knots, 4, 0.0, 2.0), Some(()));
        assert_eq!(within_domain(&knots, 4, 0.0, 2.5), None);
        assert_eq!(within_domain(&knots, 4, -0.1, 1.0), None);
        assert_eq!(within_domain(&knots, 7, 0.0, 1.0), None, "no degree");
        assert_eq!(within_domain(&[0.0, 1.0, 0.5, 2.0], 2, 0.5, 0.6), None);
    }

    #[test]
    fn a_ball_is_held_and_a_radius_not_finite_refused() {
        let mut b = Aabb3::EMPTY;
        hold_ball(&mut b, Vec3::new(1.0, 0.0, 0.0), -2.0).unwrap();
        assert_eq!(b.min, Vec3::new(-1.0, -2.0, -2.0));
        assert_eq!(b.max, Vec3::new(3.0, 2.0, 2.0));
        assert_eq!(hold_ball(&mut b, Vec3::ZERO, f64::INFINITY), None);
    }

    #[test]
    fn a_line_is_held_past_its_ends_and_a_torus_by_its_outer_ball() {
        let mut b = Aabb3::EMPTY;
        let ends = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(3.0, 0.0, -1.0)];
        hold_line(&mut b, ends, -0.5, 2.0).unwrap();
        assert_eq!(b.min, Vec3::new(0.0, 0.0, -2.0));
        assert_eq!(b.max, Vec3::new(5.0, 0.0, 0.5));
        let mut b = Aabb3::EMPTY;
        hold_torus(&mut b, Vec3::ZERO, 8.0, -2.0).unwrap();
        assert_eq!(b.max, Vec3::new(10.0, 10.0, 10.0));
    }
}
