//! A cell grid's grade: cell values blended by their distance from an origin.
//!
//! How far a cell's centre is from the grade's origin (a point, or a line or an arc as drawn),
//! the fraction of the way to the grade's range that distance is, eased by the grade's curve, and
//! a value blended by that fraction from its near value to its far value. SolidCraft's Cell Grid
//! (`solid.cell_grid` with `grade_from`) calls it and keeps the grid's choices: which values are
//! graded, their limits and the refusal text. Plain maths on values, so it lives in the open
//! maths crate (docs/layers.md, "Kernel operations, not features").
//!
//! Every function takes plain values and returns a value, or `None` on input that is no number or
//! out of its domain (a range that is not positive, a free-form segment); none panics. Validation
//! of the grid's parameters is the caller's.

use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};

use crate::profile::Seg2Geom;
use crate::vec_geom::Vec2Geom;

/// Where a grade's distances are measured from, in the plane of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradeOrigin {
    /// A point.
    Point(Vec2),
    /// A line or a circular arc, as drawn: past an end, the distance is to that end.
    Segment(Seg2),
}

/// How a grade moves from its near value to its far value over its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradeCurve {
    /// In proportion to the distance.
    Linear,
    /// Easing out of the near value and into the far one: `3t² − 2t³` (smoothstep), so the
    /// change starts and ends with no slope.
    Smooth,
}

/// How far `p` is from `origin`: exact for a point, a line and an arc. `None` for a free-form
/// segment (a Bézier, a conic) or a point or origin that is no number.
#[must_use]
pub fn origin_distance(origin: &GradeOrigin, p: Vec2) -> Option<f64> {
    if !p.is_finite() {
        return None;
    }
    let d = match origin {
        GradeOrigin::Point(o) => o.is_finite().then(|| o.dist(p))?,
        GradeOrigin::Segment(seg @ (Seg2::Line { .. } | Seg2::Arc { .. })) => seg.distance_to(p),
        GradeOrigin::Segment(_) => return None,
    };
    d.is_finite().then_some(d)
}

/// The fraction of the way from the near value to the far value at `distance` from the origin:
/// 0 at the origin, 1 at `range` and beyond, eased by `curve` between. `None` unless `distance`
/// is finite and not negative and `range` is finite and positive.
#[must_use]
pub fn grade_fraction(distance: f64, range: f64, curve: GradeCurve) -> Option<f64> {
    if !(distance.is_finite() && distance >= 0.0 && range.is_finite() && range > 0.0) {
        return None;
    }
    let t = (distance / range).min(1.0);
    Some(match curve {
        GradeCurve::Linear => t,
        GradeCurve::Smooth => t * t * (3.0 - 2.0 * t),
    })
}

/// The value a fraction `t` (0 to 1) of the way from `near` to `far`: exactly `near` at 0 and
/// exactly `far` at 1.
#[must_use]
pub fn blend(near: f64, far: f64, t: f64) -> f64 {
    near * (1.0 - t) + far * t
}

/// A cell's outline, given as offsets from its centre, scaled by `k` about the centre and placed
/// at `center`.
#[must_use]
pub fn place_scaled(offsets: &[Vec2], center: Vec2, k: f64) -> Vec<Vec2> {
    offsets.iter().map(|&q| center + q * k).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn a_point_origin_measures_straight_line_distance() {
        let o = GradeOrigin::Point(v(1.0, 2.0));
        assert_eq!(origin_distance(&o, v(4.0, 6.0)), Some(5.0));
        assert_eq!(origin_distance(&o, v(1.0, 2.0)), Some(0.0));
    }

    #[test]
    fn a_line_origin_measures_from_the_line_as_drawn() {
        let o = GradeOrigin::Segment(Seg2::Line {
            a: v(0.0, 0.0),
            b: v(10.0, 0.0),
        });
        assert!((origin_distance(&o, v(5.0, 3.0)).unwrap() - 3.0).abs() < 1e-12);
        // Past an end, from that end: a 3-4-5 triangle off the far end.
        assert!((origin_distance(&o, v(13.0, 4.0)).unwrap() - 5.0).abs() < 1e-12);
    }

    #[test]
    fn an_arc_origin_measures_radially_within_its_sweep_and_from_its_ends_outside() {
        let o = GradeOrigin::Segment(Seg2::Arc {
            center: v(0.0, 0.0),
            radius: 10.0,
            start: 0.0,
            sweep: FRAC_PI_2,
        });
        // Within the quarter: radial distance, inside and outside the circle.
        assert!((origin_distance(&o, v(0.0, 4.0)).unwrap() - 6.0).abs() < 1e-12);
        assert!((origin_distance(&o, v(9.0, 12.0)).unwrap() - 5.0).abs() < 1e-12);
        // Below the quarter's start (10, 0): from that end.
        assert!((origin_distance(&o, v(10.0, -3.0)).unwrap() - 3.0).abs() < 1e-12);
    }

    #[test]
    fn a_free_form_origin_or_a_point_that_is_no_number_has_no_distance() {
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        p[0] = v(0.0, 0.0);
        p[1] = v(1.0, 1.0);
        p[2] = v(2.0, 0.0);
        let bezier = Seg2::Bezier { n: 3, p };
        assert_eq!(
            origin_distance(&GradeOrigin::Segment(bezier), v(1.0, 0.0)),
            None
        );
        assert_eq!(
            origin_distance(&GradeOrigin::Point(v(0.0, 0.0)), v(f64::NAN, 0.0)),
            None
        );
        assert_eq!(
            origin_distance(&GradeOrigin::Point(v(f64::INFINITY, 0.0)), v(0.0, 0.0)),
            None
        );
    }

    #[test]
    fn the_fraction_runs_from_0_at_the_origin_to_1_at_the_range_and_stays_there() {
        for curve in [GradeCurve::Linear, GradeCurve::Smooth] {
            assert_eq!(grade_fraction(0.0, 50.0, curve), Some(0.0));
            assert_eq!(grade_fraction(50.0, 50.0, curve), Some(1.0));
            assert_eq!(grade_fraction(80.0, 50.0, curve), Some(1.0));
            assert_eq!(
                grade_fraction(25.0, 50.0, curve),
                Some(0.5),
                "both curves pass through the middle"
            );
        }
        assert_eq!(grade_fraction(10.0, 40.0, GradeCurve::Linear), Some(0.25));
        // Smoothstep at a quarter: 3/16 - 2/64 = 0.15625.
        assert_eq!(
            grade_fraction(10.0, 40.0, GradeCurve::Smooth),
            Some(0.15625)
        );
    }

    #[test]
    fn the_fraction_refuses_a_range_that_is_not_positive_or_a_distance_that_is_no_number() {
        for (d, r) in [
            (1.0, 0.0),
            (1.0, -2.0),
            (1.0, f64::NAN),
            (1.0, f64::INFINITY),
            (-1.0, 5.0),
            (f64::NAN, 5.0),
        ] {
            assert_eq!(
                grade_fraction(d, r, GradeCurve::Linear),
                None,
                "distance {d}, range {r}"
            );
        }
    }

    #[test]
    fn a_blend_is_exact_at_both_ends() {
        let (near, far) = (0.1, 0.7);
        assert_eq!(blend(near, far, 0.0), near);
        assert_eq!(blend(near, far, 1.0), far);
        assert!((blend(2.0, 9.0, 0.5) - 5.5).abs() < 1e-12);
        assert!(
            (blend(9.0, 2.0, 0.25) - 7.25).abs() < 1e-12,
            "a far value below the near one shrinks"
        );
    }

    #[test]
    fn a_scaled_outline_keeps_its_centre() {
        let square = [v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)];
        let placed = place_scaled(&square, v(10.0, 20.0), 0.5);
        assert_eq!(
            placed,
            vec![v(9.5, 19.5), v(10.5, 19.5), v(10.5, 20.5), v(9.5, 20.5)]
        );
    }
}
