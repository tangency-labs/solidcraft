//! Not upstream: a pcurve of a record curve on a record surface whose every point is proved
//! within a tolerance of the curve ([`proved_pcurve`]), from the span certificate's
//! [`proved_polyline`].

use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::eval::{Curve as RecordCurve, Surface as Record};
use crate::kernel::Kernel;
use crate::nurbs::certificate::{node_on, proved_polyline, Node, RailSpans};
use crate::query::distance_bound::BezierPatches;

/// A pcurve [`proved_pcurve`] makes: its knots and its control points, degree 1.
pub type ProvedPcurve = (Vec<f64>, Vec<[f64; 2]>);

/// [`proved_polyline`] for a record surface and curve. `surface` is a spline over `domain`,
/// taken in its own parameters (not recognised as an analytic surface); `curve` a spline or a
/// line, its parameter the record's, over `interval`. The ends' surface parameters are the
/// curve's ends found on the surface ([`node_on`], not trusted: the bound holds for any; an end
/// on a seam is tried at both sides of it). Returns the pcurve's knots and control points
/// (degree 1, clamped, from the interval's start to its end), every point of it proved within
/// `tol` of the curve at the same parameter. `None` where that is not proved, for a surface
/// that is no spline, or for a curve that is neither a spline nor a line.
///
/// # Errors
///
/// Those of the conversions, the projection and [`proved_polyline`].
pub fn proved_pcurve(
    k: &Kernel,
    surface: &Record,
    domain: [[f64; 2]; 2],
    curve: &RecordCurve,
    interval: [f64; 2],
    tol: f64,
) -> Result<Option<ProvedPcurve>> {
    let [t0, t1] = interval;
    if !(t0 < t1 && tol > 0.0 && tol.is_finite()) {
        return Ok(None);
    }
    if !matches!(
        surface,
        Record::Spline { .. } | Record::RationalSpline { .. }
    ) {
        return Ok(None);
    }
    // a line is the degree-1 spline through its points at the interval's ends, on the same
    // parameter (both affine in it)
    let line;
    let curve = match curve {
        RecordCurve::Spline { .. } | RecordCurve::RationalSpline { .. } => curve,
        RecordCurve::Line { start, end } => {
            let at = |t: f64| -> [f64; 3] {
                let [s0, s1, s2] = *start;
                let [e0, e1, e2] = *end;
                [s0 + t * (e0 - s0), s1 + t * (e1 - s1), s2 + t * (e2 - s2)]
            };
            line = RecordCurve::Spline {
                knots: vec![t0, t0, t1, t1],
                points: vec![at(t0), at(t1)],
            };
            &line
        }
        _ => return Ok(None),
    };
    let (surf, _) = crate::surface::from_parameters::from_parameters(k, surface, domain)?;
    let edge = crate::curve::from_parameters::from_parameters(k, curve, interval)?;
    let CurveKind::BSpline(rb) = edge.curve.kind() else {
        return Ok(None);
    };
    let Some(nurb) = rb.gw_nurb() else {
        return Ok(None);
    };
    let (q0, q1) = (
        edge.curve.evaluate_point(k, t0)?,
        edge.curve.evaluate_point(k, t1)?,
    );
    let (a, b) = (
        Node {
            t: t0,
            uv: node_on(k, &surf, q0)?.0,
        },
        Node {
            t: t1,
            uv: node_on(k, &surf, q1)?.0,
        },
    );
    let spans = RailSpans::about(nurb, q0)?;
    let patches = BezierPatches::of(k, &surf)?;
    let rail_at = |t| edge.curve.evaluate_point(k, t);
    let Some(nodes) = proved_polyline(k, &surf, &patches, &rail_at, &spans, q0, a, b, tol)? else {
        return Ok(None);
    };
    let knots = std::iter::once(t0)
        .chain(nodes.iter().map(|n| n.t))
        .chain(std::iter::once(t1))
        .collect();
    let points = nodes.iter().map(|n| [n.uv.x, n.uv.y]).collect();
    Ok(Some((knots, points)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers
    use super::*;

    const W: f64 = std::f64::consts::FRAC_1_SQRT_2;

    /// A quarter of the cylinder of radius 5 about z, from x to y, z from 0 to 10: u along the
    /// circle (rational quadratic), v along the axis.
    fn quarter_cylinder() -> Record {
        let row =
            |x: f64, y: f64, w: f64| vec![[x * w, y * w, 0.0, w], [x * w, y * w, 10.0 * w, w]];
        Record::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![row(5.0, 0.0, 1.0), row(5.0, 5.0, W), row(0.0, 5.0, 1.0)],
        }
    }

    /// The cylinder's section by the plane z = x scaled by `r / 5` across the axis: on the
    /// cylinder for `r = 5`, an ellipse from (5, 0, 5) to (0, 5, 0) there.
    fn section(r: f64) -> RecordCurve {
        let s = r / 5.0;
        RecordCurve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [5.0 * s, 0.0, 5.0, 1.0],
                [5.0 * s * W, 5.0 * s * W, 5.0 * W, W],
                [0.0, 5.0 * s, 0.0, 1.0],
            ],
        }
    }

    /// A full turn about z in four quarter arcs (rational quadratic, its parameter over [0, 1]):
    /// per point its x and y on the unit circle and its weight.
    fn full_turn() -> Vec<(f64, f64, f64)> {
        vec![
            (1.0, 0.0, 1.0),
            (1.0, 1.0, W),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, W),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, W),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, W),
            (1.0, 0.0, 1.0),
        ]
    }

    const FULL_TURN_KNOTS: [f64; 12] = [
        0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
    ];

    #[test]
    fn a_curve_on_the_surface_gets_a_proved_polyline_pcurve() {
        let k = Kernel::default();
        let tol = 1e-4;
        let (knots, points) = proved_pcurve(
            &k,
            &quarter_cylinder(),
            [[0.0, 1.0], [0.0, 1.0]],
            &section(5.0),
            [0.0, 1.0],
            tol,
        )
        .unwrap()
        .expect("a proved pcurve");
        // degree 1, clamped, one knot per node and one more at each end
        assert_eq!(knots.len(), points.len() + 2);
        assert_eq!((knots[0], knots[knots.len() - 1]), (0.0, 1.0));
        // v runs from 0.5 to 0 along a cosine: not straight, so the correspondence was halved
        assert!(points.len() > 2, "{points:?}");
        let (first, last) = (points[0], points[points.len() - 1]);
        assert!(
            (first[0]).abs() < 1e-9 && (first[1] - 0.5).abs() < 1e-9,
            "{first:?}"
        );
        assert!(
            (last[0] - 1.0).abs() < 1e-9 && last[1].abs() < 1e-9,
            "{last:?}"
        );
        // the knots increase with the nodes
        assert!(knots.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn a_ruling_line_gets_a_proved_pcurve_along_it() {
        // the cylinder's line at u = 0 (x = 5, y = 0), its parameter the record's z / 10
        let k = Kernel::default();
        let line = RecordCurve::Line {
            start: [5.0, 0.0, 0.0],
            end: [5.0, 0.0, 10.0],
        };
        let (knots, points) = proved_pcurve(
            &k,
            &quarter_cylinder(),
            [[0.0, 1.0], [0.0, 1.0]],
            &line,
            [0.25, 0.75],
            1e-6,
        )
        .unwrap()
        .expect("a pcurve");
        assert_eq!(knots.first(), Some(&0.25));
        assert_eq!(knots.last(), Some(&0.75));
        assert_eq!(knots.len(), points.len() + 2);
        for p in &points {
            assert!(p[0].abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn a_curve_off_the_surface_gets_none() {
        let k = Kernel::default();
        let made = proved_pcurve(
            &k,
            &quarter_cylinder(),
            [[0.0, 1.0], [0.0, 1.0]],
            &section(5.1),
            [0.0, 1.0],
            1e-4,
        )
        .unwrap();
        assert!(made.is_none());
        // and a line off the surface gets none either
        let line = RecordCurve::Line {
            start: [6.0, 0.0, 0.0],
            end: [6.0, 0.0, 10.0],
        };
        let k = Kernel::default();
        let none = proved_pcurve(
            &k,
            &quarter_cylinder(),
            [[0.0, 1.0], [0.0, 1.0]],
            &line,
            [0.0, 1.0],
            1e-4,
        )
        .unwrap();
        assert!(none.is_none());
    }

    /// Two rail knots close together (#32511, from review): the cylinder's line at u = 0 as a
    /// quadratic spline whose speed changes at knots 0.5 and 0.5 + `gap`, a gap a rounding
    /// wide (inside `CLOSE_CUTS`) and one a little wider. The crossings near each other are cut
    /// as a group, so either the pcurve is refused or every point of it, in the sliver between
    /// the knots as elsewhere, is within the tolerance of the rail at the same parameter. The
    /// rounding-wide gap is refused (its nodes would be closer than `CLOSE_CUTS`); the wider one
    /// must be proved.
    #[test]
    fn a_rail_with_two_knots_close_together_gets_a_pcurve_bounded_on_every_span() {
        use crate::geom::vector2d::Point2;
        let tol = 1e-6;
        let domain = [[0.0, 1.0], [0.0, 1.0]];
        for gap in [2e-11, 3e-10] {
            let k = Kernel::default();
            let (a, b) = (0.5, 0.5 + gap);
            let rail = RecordCurve::Spline {
                knots: vec![0.0, 0.0, 0.0, a, b, 1.0, 1.0, 1.0],
                points: [0.0, 3.0, 5.0, 6.0, 10.0]
                    .iter()
                    .map(|&z| [5.0, 0.0, z])
                    .collect(),
            };
            let Some((knots, points)) =
                proved_pcurve(&k, &quarter_cylinder(), domain, &rail, [0.0, 1.0], tol).unwrap()
            else {
                // nodes closer than `CLOSE_CUTS` in t are refused; a wider gap is proved
                assert!(gap < 1e-10, "refused with knots {gap} apart");
                continue;
            };
            assert_eq!(knots.len(), points.len() + 2, "{gap}");
            assert!(knots.windows(2).all(|w| w[0] <= w[1]), "{gap} {knots:?}");
            let (surf, _) =
                crate::surface::from_parameters::from_parameters(&k, &quarter_cylinder(), domain)
                    .unwrap();
            let edge =
                crate::curve::from_parameters::from_parameters(&k, &rail, [0.0, 1.0]).unwrap();
            // node i sits at knots[i + 1]; the pcurve is the straight line between nodes
            let ts = &knots[1..knots.len() - 1];
            let pcurve_at = |t: f64| -> [f64; 2] {
                let i = ts
                    .iter()
                    .rposition(|&s| s <= t)
                    .unwrap_or(0)
                    .min(ts.len() - 2);
                let (s0, s1) = (ts[i], ts[i + 1]);
                let f = if s1 > s0 {
                    ((t - s0) / (s1 - s0)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (p, q) = (points[i], points[i + 1]);
                [p[0] + f * (q[0] - p[0]), p[1] + f * (q[1] - p[1])]
            };
            let mut at: Vec<f64> = (0..=400).map(|i| f64::from(i) / 400.0).collect();
            at.extend((0..=8).map(|i| a + gap * f64::from(i) / 8.0));
            at.extend(ts.iter().copied());
            for t in at {
                let [u, v] = pcurve_at(t);
                let on = surf.evaluate_point(&k, Point2::new(u, v)).unwrap();
                let want = edge.curve.evaluate_point(&k, t).unwrap();
                let off = on.distance(want);
                assert!(off <= tol, "{gap}: {off} at t = {t}");
            }
        }
    }

    /// A full-turn cone about z (radius 5 at z = 0 to 3 at z = 10, u round the axis in four
    /// quarter arcs, v along it) closes across u = 0 and 1, and its rim at z = 0 is one closed
    /// circle edge, its parameter the cone's u: both its ends lie at (5, 0, 0), one point on the
    /// seam. Found there, they are one (u, v), and no pcurve runs once round from a point to
    /// itself; tried at both sides of the seam, the rim gets its pcurve from u = 0 to u = 1 (or
    /// back), on v = 0 all along.
    #[test]
    fn a_closed_rim_round_a_full_turn_cone_gets_a_pcurve_across_its_seam() {
        let k = Kernel::default();
        let cone = Record::RationalSpline {
            u_knots: FULL_TURN_KNOTS.to_vec(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: full_turn()
                .into_iter()
                .map(|(x, y, w)| {
                    vec![
                        [5.0 * x * w, 5.0 * y * w, 0.0, w],
                        [3.0 * x * w, 3.0 * y * w, 10.0 * w, w],
                    ]
                })
                .collect(),
        };
        let rim = RecordCurve::RationalSpline {
            knots: FULL_TURN_KNOTS.to_vec(),
            homogeneous: full_turn()
                .into_iter()
                .map(|(x, y, w)| [5.0 * x * w, 5.0 * y * w, 0.0, w])
                .collect(),
        };
        let (knots, points) =
            proved_pcurve(&k, &cone, [[0.0, 1.0], [0.0, 1.0]], &rim, [0.0, 1.0], 1e-6)
                .unwrap()
                .expect("a pcurve across the seam");
        assert_eq!((knots[0], knots[knots.len() - 1]), (0.0, 1.0));
        assert_eq!(knots.len(), points.len() + 2);
        let (first, last) = (points[0], points[points.len() - 1]);
        assert_eq!((first[0] - last[0]).abs(), 1.0, "{first:?} {last:?}");
        for p in &points {
            assert!(p[1].abs() < 1e-9, "{p:?}");
        }
        // once round, monotone in u
        let up = points.windows(2).all(|w| w[0][0] <= w[1][0]);
        let down = points.windows(2).all(|w| w[0][0] >= w[1][0]);
        assert!(up || down, "{points:?}");
    }
}
