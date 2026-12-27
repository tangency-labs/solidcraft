//! A clamped spline carried on straight past an end, to a given point.
use cad_values::Vec3;

/// The least share of a knot range a carried piece's own knot span may be: less and its end knot
/// is the old one over again, to rounding.
const LEAST_SPAN_SHARE: f64 = 1e-9;

/// The clamped spline of knots `knots` and homogeneous control points `points` carried on
/// straight from its first point to `head` and from its last to `tail`, each a point and the
/// parameter span of its piece. A piece is one more Bezier span of the curve's degree, its
/// control points evenly spaced from the old end to the point at the old end's weight, so the
/// curve before it is unchanged and keeps its parameters. Whether the piece is tangent to the
/// curve is the caller's choice of point. Returns the knots and control points; `None` where the
/// knots are not clamped for the points, no end is asked for, or a span is too short against
/// the knot range to be a knot span.
#[must_use]
pub fn carried_straight(
    knots: &[f64],
    points: &[[f64; 4]],
    head: Option<(Vec3, f64)>,
    tail: Option<(Vec3, f64)>,
) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    let degree = knots
        .len()
        .checked_sub(points.len() + 1)
        .filter(|&p| p > 0)?;
    let (&a, &b) = (knots.first()?, knots.last()?);
    let clamped = |run: Option<&[f64]>, at: f64| run.is_some_and(|r| r.iter().all(|&k| k == at));
    if !(clamped(knots.get(..=degree), a) && clamped(knots.get(points.len()..), b) && a < b) {
        return None;
    }
    let least = LEAST_SPAN_SHARE * (b - a);
    // The new end knots, each a span of its own.
    let start = match head {
        Some((_, span)) => Some(a - span).filter(|&k| k.is_finite() && a - k > least)?,
        None => a,
    };
    let end = match tail {
        Some((_, span)) => Some(b + span).filter(|&k| k.is_finite() && k - b > least)?,
        None => b,
    };
    if head.is_none() && tail.is_none() {
        return None;
    }
    let piece = |[x, y, z, w]: [f64; 4], to: Vec3| {
        (1..=degree).map(move |k| {
            let s = k as f64 / degree as f64;
            [
                x + (to.x * w - x) * s,
                y + (to.y * w - y) * s,
                z + (to.z * w - z) * s,
                w,
            ]
        })
    };
    let mut knots = knots.to_vec();
    let mut points = points.to_vec();
    if let Some((to, _)) = tail {
        let old = *points.last()?;
        points.extend(piece(old, to));
        knots.pop();
        knots.extend(std::iter::repeat_n(end, degree + 1));
    }
    if let Some((to, _)) = head {
        let old = *points.first()?;
        let mut before: Vec<[f64; 4]> = piece(old, to).collect();
        before.reverse();
        before.append(&mut points);
        points = before;
        let mut earlier: Vec<f64> = std::iter::repeat_n(start, degree + 1).collect();
        earlier.extend(knots.into_iter().skip(1));
        knots = earlier;
    }
    Some((knots, points))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quadratic over [0, 2] from (0, 0, 0) by (1, 0, 0) to (2, 0, 0), its last weight 2
    /// (homogeneous (4, 0, 0, 2)). Carried to x = 3 over a span of 1, the tail piece's points
    /// are halfway, x = 2.5, and x = 3, each times the end's weight 2: 5 and 6. The knots end
    /// 2, 2 (one fewer than before) then 3, 3, 3. Carried to x = -1 over a span of 0.5, the
    /// head piece's points from the far end are x = -1 and -0.5 (weight 1), and the knots begin
    /// -0.5 three times, then 0, 0.
    #[test]
    fn a_spline_is_carried_on_straight_from_both_ends() {
        let knots = [0.0, 0.0, 0.0, 2.0, 2.0, 2.0];
        let points = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 2.0],
        ];
        let head = Some((
            Vec3 {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
            0.5,
        ));
        let tail = Some((
            Vec3 {
                x: 3.0,
                y: 0.0,
                z: 0.0,
            },
            1.0,
        ));
        let (k, p) = carried_straight(&knots, &points, head, tail).unwrap();
        assert_eq!(k, [-0.5, -0.5, -0.5, 0.0, 0.0, 2.0, 2.0, 3.0, 3.0, 3.0]);
        let x: Vec<[f64; 2]> = p.iter().map(|p| [p[0], p[3]]).collect();
        assert_eq!(
            x,
            [
                [-1.0, 1.0],
                [-0.5, 1.0],
                [0.0, 1.0],
                [1.0, 1.0],
                [4.0, 2.0],
                [5.0, 2.0],
                [6.0, 2.0]
            ]
        );
    }

    /// A span of 1e-12 on a range of 2 is under 2e-9, and 2 + 1e-20 is 2 itself: neither is a
    /// knot span, so nothing is made.
    #[test]
    fn a_span_lost_in_the_end_knot_is_refused() {
        let knots = [0.0, 0.0, 2.0, 2.0];
        let points = [[0.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0]];
        for span in [1e-12, 1e-20] {
            let to = Vec3 {
                x: 3.0,
                y: 0.0,
                z: 0.0,
            };
            assert_eq!(
                carried_straight(&knots, &points, None, Some((to, span))),
                None
            );
            assert_eq!(
                carried_straight(&knots, &points, Some((to, span)), None),
                None
            );
        }
    }
}
