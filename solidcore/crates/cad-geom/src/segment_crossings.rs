//! Where a Bézier or conic segment of a profile crosses a line or a circle, from its control points.
//!
//! Taken along the segment, the implicit equation of the line or the circle is a polynomial in the
//! segment's parameter. For a Bézier of degree `n` with control points `p_i`, the line through `a`
//! and `b` gives `(b - a) × (P(t) - a)`, of degree `n`, and the circle of centre `c` and radius `r`
//! gives `|P(t) - c|² - r²`, of degree `2n`. A conic is a rational Bézier of degree 2,
//! `P = Σ B_i w_i p_i / Σ B_i w_i`, with weights `w_i` above 0: times its denominator, which is then
//! above 0 too, the line's is `Σ B_i w_i (b - a) × (p_i - a)` and the circle's
//! `|Σ B_i w_i (p_i - c)|² - r² (Σ B_i w_i)²`, of degree 4 (the product of two polynomials in
//! Bernstein form is one: G. Farin, *Curves and Surfaces for CAGD*, 5th ed., §5.11). Their Bernstein
//! coefficients come from the control points and the weights, each with a bound on its rounding, and
//! where the polynomial changes sign ([`Bernstein::sign_changes`]) the segment goes over from one side
//! of the line or circle to the other. A segment that only touches the line or circle, or runs
//! within rounding of it, changes no sign there.
//!
//! Not upstream. Deviations: none.

use cad_values::{Seg2, Vec2};

use crate::bernstein::Bernstein;
use crate::sketch::bezier_controls;
use crate::vec_geom::Vec2Geom;

/// The unit rounding of a double.
const ROUND: f64 = f64::EPSILON;

/// The control points of a Bézier or conic segment, each with its weight; `None` for a line or an
/// arc, which have closed forms, and for a conic of weight 0 or less, which runs through infinity.
fn weighted(seg: &Seg2) -> Option<Vec<(Vec2, f64)>> {
    let controls = match *seg {
        Seg2::Cubic { p0, p1, p2, p3 } => vec![(p0, 1.0), (p1, 1.0), (p2, 1.0), (p3, 1.0)],
        Seg2::Conic { a, apex, b, w } if w > 0.0 && w.is_finite() => {
            vec![(a, 1.0), (apex, w), (b, 1.0)]
        }
        Seg2::Bezier { n, ref p } => bezier_controls(n, p).iter().map(|q| (*q, 1.0)).collect(),
        Seg2::Line { .. } | Seg2::Arc { .. } | Seg2::Conic { .. } => return None,
    };
    controls
        .iter()
        .all(|(p, _)| p.x.is_finite() && p.y.is_finite())
        .then_some(controls)
}

/// The parameters in 0..1, ascending, where the Bézier or conic `seg` crosses the line through `a`
/// and `b`, the whole line, past both: where it goes over from one side of it to the other. A line or
/// an arc, a conic of weight 0 or less, or `a` at `b` give none.
#[must_use]
pub fn line_crossings(seg: &Seg2, a: Vec2, b: Vec2) -> Vec<f64> {
    let Some(controls) = weighted(seg) else {
        return Vec::new();
    };
    let d = b - a;
    let long = d.len2();
    if long.is_nan() || long <= 0.0 {
        return Vec::new();
    }
    let c: Vec<f64> = controls.iter().map(|(p, w)| w * d.cross(*p - a)).collect();
    // Two differences for `d`, two for `p - a`, two products, their difference and the weight's
    // product: each rounded once, by at most half of `ROUND` of the terms.
    let e = controls
        .iter()
        .map(|(p, w)| {
            let q = *p - a;
            8.0 * ROUND * w * ((d.x * q.y).abs() + (d.y * q.x).abs())
        })
        .collect();
    Bernstein { c, e }.sign_changes()
}

/// The parameters in 0..1, ascending, where the Bézier or conic `seg` crosses the circle round
/// `centre` of `radius`: where it goes over from inside it to outside or back. A line or an arc, a
/// conic of weight 0 or less, or a radius that is not above 0 give none.
#[must_use]
pub fn circle_crossings(seg: &Seg2, centre: Vec2, radius: f64) -> Vec<f64> {
    let Some(controls) = weighted(seg) else {
        return Vec::new();
    };
    let usable = radius > 0.0 && radius.is_finite() && centre.x.is_finite() && centre.y.is_finite();
    if !usable {
        return Vec::new();
    }
    // The numerator from the centre, `w_i (p_i - c)`, and the denominator, `w_i` (exact).
    let h: Vec<Vec2> = controls.iter().map(|(p, w)| (*p - centre) * *w).collect();
    let (hx, hy) = (Bernstein::of(&h, |p| p.x), Bernstein::of(&h, |p| p.y));
    let weights = Bernstein {
        c: controls.iter().map(|(_, w)| *w).collect(),
        e: vec![0.0; controls.len()],
    };
    hx.times(&hx)
        .plus(&hy.times(&hy))
        .less(radius * radius, &weights.times(&weights))
        .sign_changes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// The parabola `y = x²` from x = -1 to 1: at parameter `t`, `x = 2t - 1` (the rational
    /// quadratic of weight 1 over (-1, 1), (0, -1), (1, 1)).
    fn parabola() -> Seg2 {
        Seg2::Conic {
            a: v(-1.0, 1.0),
            apex: v(0.0, -1.0),
            b: v(1.0, 1.0),
            w: 1.0,
        }
    }

    fn near(got: &[f64], want: &[f64]) -> bool {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12)
    }

    #[test]
    fn a_parabola_crosses_a_line_and_a_circle_where_the_closed_forms_put_it() {
        // y = 1/4 meets y = x² at x = ±1/2, t = 1/4 and 3/4.
        let got = line_crossings(&parabola(), v(-5.0, 0.25), v(5.0, 0.25));
        assert!(near(&got, &[0.25, 0.75]), "{got:?}");
        // x² + x⁴ = 5/16 at x² = 1/4: the same two points on the circle of radius √5 / 4.
        let got = circle_crossings(&parabola(), v(0.0, 0.0), 5.0_f64.sqrt() / 4.0);
        assert!(near(&got, &[0.25, 0.75]), "{got:?}");
        // The line through both the parabola's ends is crossed nowhere between them.
        assert!(line_crossings(&parabola(), v(-1.0, 1.0), v(1.0, 1.0)).is_empty());
    }

    #[test]
    fn a_touch_is_no_crossing() {
        // y = 0 touches y = x² at its vertex, and the unit circle round (0, 1) touches it there too
        // (its curvature, 1, is below the parabola's, 2): neither side changes.
        assert!(line_crossings(&parabola(), v(-1.0, 0.0), v(1.0, 0.0)).is_empty());
        assert!(circle_crossings(&parabola(), v(0.0, 1.0), 1.0).is_empty());
        // A quarter of the unit circle, as a conic of weight √2 / 2, lies on the circle all along.
        let quarter = Seg2::Conic {
            a: v(1.0, 0.0),
            apex: v(1.0, 1.0),
            b: v(0.0, 1.0),
            w: std::f64::consts::FRAC_1_SQRT_2,
        };
        assert!(circle_crossings(&quarter, v(0.0, 0.0), 1.0).is_empty());
        // It crosses the diagonal at its middle, t = 1/2 by symmetry: where the search halves it.
        let got = line_crossings(&quarter, v(0.0, 0.0), v(2.0, 2.0));
        assert!(near(&got, &[0.5]), "{got:?}");
    }

    #[test]
    fn a_cubic_crosses_a_line_where_it_goes_over_to_the_other_side() {
        // The cubic Bézier with controls 0, 1, -1, 0 in y over x = t: y = 3t(1 - t)² - 3t²(1 - t) =
        // 3t(1 - t)(1 - 2t). It meets the x axis at both ends and crosses it at t = 1/2 only, and it
        // crosses y = 0.1 twice, where 3t(1 - t)(1 - 2t) = 0.1, both below t = 1/2 (its peak there is
        // 0.29).
        let cubic = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(1.0 / 3.0, 1.0),
            p2: v(2.0 / 3.0, -1.0),
            p3: v(1.0, 0.0),
        };
        let got = line_crossings(&cubic, v(0.0, 0.0), v(1.0, 0.0));
        assert!(near(&got, &[0.5]), "{got:?}");
        let got = line_crossings(&cubic, v(0.0, 0.1), v(1.0, 0.1));
        assert_eq!(got.len(), 2, "{got:?}");
        for t in got {
            assert!(
                (3.0 * t * (1.0 - t) * (1.0 - 2.0 * t) - 0.1).abs() < 1e-14,
                "{t}"
            );
        }
    }

    #[test]
    fn a_conic_that_dips_a_few_nanometres_into_a_circle_crosses_it_where_it_comes_out() {
        // From (6, 8) on the circle of radius 10 round the origin, with its apex at (9.99, 5)
        // (rho 0.5, weight 1): it leaves the start 0.0012 rad inside the tangent, (10, 5), and
        // runs at most 5.8e-6 inside the circle before it crosses it, 0.019344 from its start
        // (by bisection on |P(t)| - 10 of the conic's points). Its start, on the circle, is no
        // crossing.
        let conic = Seg2::Conic {
            a: v(6.0, 8.0),
            apex: v(9.99, 5.0),
            b: v(12.0, 5.0),
            w: 1.0,
        };
        let got = circle_crossings(&conic, v(0.0, 0.0), 10.0);
        assert_eq!(got.len(), 1, "{got:?}");
        let p = conic.point_at(got[0]);
        assert!((p.len() - 10.0).abs() < 1e-12, "{p:?}");
        assert!((p.dist(v(6.0, 8.0)) - 0.019344).abs() < 1e-6, "{p:?}");
        // It ends on the circle of radius 5 round (12, 0), tangent to it: no crossing either.
        assert!(circle_crossings(&conic, v(12.0, 0.0), 5.0).is_empty());
    }

    #[test]
    fn hostile_input_gives_no_crossing() {
        let nan = Seg2::Conic {
            a: v(f64::NAN, 0.0),
            apex: v(1.0, 1.0),
            b: v(2.0, 0.0),
            w: 1.0,
        };
        assert!(circle_crossings(&nan, v(0.0, 0.0), 1.0).is_empty());
        assert!(line_crossings(&nan, v(0.0, 0.0), v(1.0, 0.0)).is_empty());
        let negative = Seg2::Conic {
            a: v(0.0, 0.0),
            apex: v(1.0, 1.0),
            b: v(2.0, 0.0),
            w: -0.5,
        };
        assert!(line_crossings(&negative, v(0.0, 0.5), v(2.0, 0.5)).is_empty());
        assert!(circle_crossings(&parabola(), v(0.0, 0.0), f64::INFINITY).is_empty());
        assert!(circle_crossings(&parabola(), v(0.0, 0.0), 0.0).is_empty());
        assert!(line_crossings(&parabola(), v(0.0, 0.5), v(0.0, 0.5)).is_empty());
        let huge = Seg2::Cubic {
            p0: v(-1e300, 0.0),
            p1: v(1e300, 1e300),
            p2: v(-1e300, -1e300),
            p3: v(1e300, 0.0),
        };
        let _ = circle_crossings(&huge, v(0.0, 0.0), 1.0);
        let _ = line_crossings(&huge, v(0.0, 0.0), v(1.0, 0.0));
    }
}
