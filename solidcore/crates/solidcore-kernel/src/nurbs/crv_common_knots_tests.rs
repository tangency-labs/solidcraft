use super::*;
use crate::nurbs::crv_tool::p2::make_compatible_exact;

fn pt(x: f64, y: f64, z: f64) -> CPoint {
    CPoint::new(x, y, z, NOW)
}

fn curve(points: &[[f64; 3]], degree: usize, knots: &[f64]) -> Curve {
    Curve::new(
        points.iter().map(|&[x, y, z]| pt(x, y, z)).collect(),
        degree,
        knots.to_vec(),
    )
    .unwrap()
}

/// `c` with each of `knots` inserted once: the same curve, one control point more for each.
fn inserted(c: &Curve, knots: &[f64]) -> Curve {
    knots
        .iter()
        .fold(c.clone(), |c, &t| c.insert_knot(t, 1).unwrap())
}

const BEZIER: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

/// One cubic arc, on `[0, 1]`.
fn arc() -> Curve {
    curve(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, -1.0, 0.0],
            [3.0, 0.0, 0.0],
        ],
        3,
        &BEZIER,
    )
}

/// The rows' first two and last two control points as the exact union has them.
fn union_ends(curves: &[Curve]) -> Vec<Vec<CPoint>> {
    let mut union: Vec<Curve> = curves.to_vec();
    for c in &mut union {
        c.reparam_to_interval(Interval::new(0.0, 1.0)).unwrap();
    }
    make_compatible_exact(&mut union).unwrap();
    union
        .iter()
        .map(|c| {
            let p = c.cpts();
            vec![p[0], p[1], p[p.len() - 2], p[p.len() - 1]]
        })
        .collect()
}

/// Three rows that are each a single polynomial piece cut at knots of their own: a cubic arc on
/// `[0, 2]` cut at 0.6 and 1.2 (0.3 and 0.6 on `[0, 1]`), another cubic arc cut at 0.25, 0.5 and
/// 0.75, and a straight line (degree 1, no knot). The exact union is cubic with the five
/// interior knots 0.25, 0.3, 0.5, 0.6, 0.75: nine control points a row. Each row is one cubic
/// polynomial over `[0, 1]`, so it is C∞ at every interior knot and A5.8 removes any of them
/// with an error of rounding only; the first (0.25) and last (0.75) are kept, so the result is
/// cubic on `0⁴, 0.25, 0.75, 1⁴`: 4 + 2 = 6 points a row, each row within rounding of its own
/// curve, and each row's first two and last two points the union's, bit for bit.
#[test]
fn rows_of_one_polynomial_each_keep_only_the_end_knots() {
    let a = inserted(
        &curve(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [2.0, -1.0, 0.0],
                [3.0, 0.0, 0.0],
            ],
            3,
            &[0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0],
        ),
        &[0.6, 1.2],
    );
    let b = inserted(
        &curve(
            &[
                [0.0, 0.0, 5.0],
                [1.0, 3.0, 5.0],
                [2.0, -2.0, 5.0],
                [3.0, 1.0, 5.0],
            ],
            3,
            &BEZIER,
        ),
        &[0.25, 0.5, 0.75],
    );
    let line = curve(
        &[[0.0, 0.0, 10.0], [3.0, 0.0, 10.0]],
        1,
        &[0.0, 0.0, 1.0, 1.0],
    );
    let given = [a, b, line];
    let made = common_knots_within(&given, 1e-9).unwrap().unwrap();
    assert_eq!(made.curves.len(), 3);
    for c in &made.curves {
        assert_eq!(c.degree(), 3);
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.25, 0.75, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(c.cpts().len(), 6);
    }
    assert!(made.bound <= 1e-9, "{}", made.bound);
    for (c, ends) in made.curves.iter().zip(union_ends(&given)) {
        let p = c.cpts();
        assert_eq!(vec![p[0], p[1], p[4], p[5]], ends);
    }
}

/// A row with a knot it needs: the cubic B-spline on `0⁴, 0.5, 1⁴` with the points P0…P4 =
/// (0, 1), (1, 3), (2, 0), (3, 3), (4, 1) (z = 1). A5.8 removes 0.5 (r = 4, s = 1, every α ½)
/// from both ends, 2 P1 − P0 and 2 P3 − P4, and compares P2 with their midpoint: off by
/// |P2 − P1 − P3 + (P0 + P4) / 2| = |0 − 3 − 3 + 1| = 5 in y (0 in x and z), so the curve is
/// two cubics there, not one, however it is cut, and 0.5 stays at any tolerance below that.
/// It is cut also at 0.2; beside it the
/// cubic arc cut at 0.2, 0.4 and 0.8. The union's interior knots are 0.2, 0.4, 0.5, 0.8: 0.2 and
/// 0.8 are kept, 0.4 lies inside a polynomial piece of both rows (removed), 0.5 is the
/// B-spline's own (stays). So the rows come out on `0⁴, 0.2, 0.5, 0.8, 1⁴`, 7 points each.
#[test]
fn a_knot_one_row_needs_stays_for_every_row() {
    let spline = inserted(
        &curve(
            &[
                [0.0, 1.0, 1.0],
                [1.0, 3.0, 1.0],
                [2.0, 0.0, 1.0],
                [3.0, 3.0, 1.0],
                [4.0, 1.0, 1.0],
            ],
            3,
            &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        ),
        &[0.2],
    );
    let given = [inserted(&arc(), &[0.2, 0.4, 0.8]), spline];
    let made = common_knots_within(&given, 1e-6).unwrap().unwrap();
    for c in &made.curves {
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.2, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(c.cpts().len(), 7);
    }
    assert!(made.bound <= 1e-6, "{}", made.bound);
}

/// Nothing to gain or nothing proved gives no result: two rows whose union has only the two
/// kept knots (0.3 and 0.6), and a rational row. Fewer than two rows and a tolerance that is
/// not a positive number are refused.
#[test]
fn no_result_where_nothing_goes_and_refusals() {
    let two = [inserted(&arc(), &[0.3]), inserted(&arc(), &[0.6])];
    assert_eq!(common_knots_within(&two, 1e-6).unwrap(), None);
    let mut rational = inserted(&arc(), &[0.25, 0.5, 0.75]);
    rational.non_rat_to_rat();
    let with_rational = [inserted(&arc(), &[0.3, 0.6]), rational];
    assert_eq!(common_knots_within(&with_rational, 1e-6).unwrap(), None);
    assert!(common_knots_within(&[arc()], 1e-6).is_err());
    for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(common_knots_within(&two, tol).is_err(), "{tol}");
    }
}

/// A knot vector that is not its curve's is refused before the reparameterisation, which sets
/// the end knots and would make it one: `CodeRabbit`'s example on #35144, a cubic of seven points
/// on `0³, 0.125, 0.5, 1, 1.5, 2⁴` (three zeros, not four), comes out of `reparam_to_interval`
/// as the clamped `0⁴, 0.25, 0.5, 0.75, 1⁴` of a cubic cut at 0.25, 0.5 and 0.75, a different
/// curve. So do a vector one knot short, one that decreases and one over a span of no length.
#[test]
fn a_knot_vector_not_the_curves_is_refused_before_it_is_moved() {
    let cut = inserted(&arc(), &[0.25, 0.5, 0.75]);
    let good = inserted(&arc(), &[0.3, 0.6]);
    let with = |knots: &[f64]| Curve::new(cut.cpts().to_vec(), 3, knots.to_vec()).unwrap();
    for knots in [
        &[0.0, 0.0, 0.0, 0.125, 0.5, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0][..],
        &[0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0][..],
        &[0.0, 0.0, 0.0, 0.0, 0.5, 0.25, 0.75, 1.0, 1.0, 1.0, 1.0][..],
        &[1.0; 11][..],
    ] {
        let bad = with(knots);
        assert!(
            common_knots_within(&[good.clone(), bad.clone()], 1e-6).is_err(),
            "{knots:?}"
        );
        assert!(
            common_knots_within(&[bad, good.clone()], 1e-6).is_err(),
            "{knots:?}"
        );
    }
    // the same points on their own clamped vector are taken
    let clamped = with(&[0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0]);
    assert!(common_knots_within(&[good, clamped], 1e-6)
        .unwrap()
        .is_some());
}
