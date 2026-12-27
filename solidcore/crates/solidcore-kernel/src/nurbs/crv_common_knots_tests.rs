use super::*;
use crate::math::Vec3;
use crate::nurbs::crv_tool::p2::make_compatible_exact;
use crate::nurbs::knots::Side;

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
    let made = common_knots_within(&given, 1e-9, None).unwrap().unwrap();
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
    let made = common_knots_within(&given, 1e-6, None).unwrap().unwrap();
    for c in &made.curves {
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.2, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(c.cpts().len(), 7);
    }
    assert!(made.bound <= 1e-6, "{}", made.bound);
}

/// Rows given as Bezier pieces, as a sketch spline is (every inner knot three times over), come
/// out on simple knots: the B-spline of the test before, its own knot 0.5 and a cut at 0.2 both
/// full, beside the arc cut full at 0.3 and 0.6. Both are C2 throughout, so each knot thins to
/// one. Of the union 0.2, 0.3, 0.5, 0.6 the first and last are kept, once each, 0.3 goes (inside
/// a polynomial piece of both rows) and 0.5 stays (the B-spline's own): `0⁴, 0.2, 0.5, 0.6, 1⁴`,
/// seven points a row, C2 by its knots, so no face built on the rows is cut inside
/// (tangency-labs/solidcraft#35144: a kept knot left full was a crease once a point beside it
/// moved). The ends are the full union's, bit for bit.
#[test]
fn rows_of_bezier_pieces_come_out_on_simple_knots() {
    let spline = curve(
        &[
            [0.0, 1.0, 1.0],
            [1.0, 3.0, 1.0],
            [2.0, 0.0, 1.0],
            [3.0, 3.0, 1.0],
            [4.0, 1.0, 1.0],
        ],
        3,
        &[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
    );
    let given = [
        inserted(&spline, &[0.2, 0.2, 0.2, 0.5, 0.5]),
        inserted(&arc(), &[0.3, 0.3, 0.3, 0.6, 0.6, 0.6]),
    ];
    let made = common_knots_within(&given, 1e-6, None).unwrap().unwrap();
    for (c, ends) in made.curves.iter().zip(union_ends(&given)) {
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.2, 0.5, 0.6, 1.0, 1.0, 1.0, 1.0]
        );
        let p = c.cpts();
        assert_eq!(vec![p[0], p[1], p[5], p[6]], ends);
    }
    assert!(made.bound <= 1e-6, "{}", made.bound);
}

/// A row with a crease inside gives no result: two cubic pieces that meet at (1, 1) going up by
/// 45° and coming down by 45° (0.5 three times over, no removal of it within any small
/// tolerance). A point moved beside that knot would turn the crease.
#[test]
fn a_row_with_a_crease_gives_no_result() {
    let creased = curve(
        &[
            [0.0, 0.0, 0.0],
            [0.3, 0.3, 0.0],
            [0.6, 0.6, 0.0],
            [1.0, 1.0, 0.0],
            [1.4, 0.6, 0.0],
            [1.7, 0.3, 0.0],
            [2.0, 0.0, 0.0],
        ],
        3,
        &[0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
    );
    let given = [creased, inserted(&arc(), &[0.25, 0.5, 0.75])];
    assert_eq!(common_knots_within(&given, 1e-6, None).unwrap(), None);
}

/// A cubic on `0⁴, knots, 1⁴` with the heights `y` (four more than the knots), at `z`, whose
/// points stand at 100 times their knots' averages: x(t) = 100 t, so it runs at 100 along x
/// whatever its heights.
fn along_x<const K: usize, const P: usize>(knots: [f64; K], y: [f64; P], z: f64) -> Curve {
    let mut u = vec![0.0; 4];
    u.extend(knots);
    u.extend([1.0; 4]);
    let points: Vec<[f64; 3]> = y
        .iter()
        .zip(u.windows(5))
        .map(|(&y, w)| [100.0 * (w[1] + w[2] + w[3]) / 3.0, y, z])
        .collect();
    curve(&points, 3, &u)
}

/// `c` with each interior knot full, its Bezier pieces, and the knot `from` then moved to `to`:
/// the same curve, the two pieces beside that knot on new widths.
fn joint_moved(c: &Curve, from: f64, to: f64) -> Curve {
    let full = inner_knots(c)
        .into_iter()
        .fold(c.clone(), |c, k| c.insert_knot(k.at, 2).unwrap());
    let knots = full.knots().iter().map(|&u| if u == from { to } else { u });
    Curve::new(full.cpts().to_vec(), 3, knots.collect()).unwrap()
}

/// Two rows whose joints nearly agree, moved onto one knot as a loft moves them
/// (tangency-labs/solidcraft#34057, two dense waves whose lighter loft came back on the full
/// union, in eight faces): C2 cubics with x = 100 t on the inner knots 0.2, 0.5, 0.8 and 0.3,
/// 0.5 + 8e-7, 0.7, given as Bezier pieces with the middle joint of both at 0.5 + 4e-7. The two
/// pieces beside it (0.3 wide in the first row, 0.2 in the second, d = 4e-7 longer and shorter)
/// keep their points, so the speed jumps there by 100 · 2d / 0.3 and 100 · 2d / 0.2. Between
/// the union's knots 0.3 and 0.7, h = 0.2 to either side, the joint's point is off where one speed
/// has it by the jump times h / 6: 8.9e-6 and 1.33e-5. Both are past the 5e-6 allowed (and within
/// 2e-5): the knot stays full in place. On their own knots both rows are the C2 cubics again. Of the
/// union 0.2, 0.3, 0.5, 0.5 + 8e-7, 0.7, 0.8 one of the near pair goes and the others stay (each
/// is a knot a row needs, by more than 0.1 in y): nine points a row on simple knots, each row
/// within 5e-6 of its cubic (its knots back within the rounding of the widths' ratios, 1e-12 at
/// the most: 1e-10 at a speed of 100).
#[test]
fn rows_moved_onto_a_shared_knot_come_out_on_simple_knots() {
    let (one, other, shared) = (0.5, 0.5 + 8e-7, 0.5 + 4e-7);
    let low = along_x([0.2, one, 0.8], [0.0, 1.0, -1.0, 1.0, -1.0, 1.0, 0.0], 0.0);
    let high = along_x([0.3, other, 0.7], [1.0, 0.0, 2.0, -1.0, 1.0, 0.0, 1.0], 5.0);
    let mut given = [
        joint_moved(&low, one, shared),
        joint_moved(&high, other, shared),
    ];
    make_compatible_exact(&mut given).unwrap();
    for c in &given {
        assert_eq!(c.remove_knot(shared, 1, 5e-6).unwrap().removed, 0);
        assert_eq!(c.remove_knot(shared, 1, 2e-5).unwrap().removed, 1);
    }
    let made = common_knots_within(&given, 5e-6, None).unwrap().unwrap();
    assert!(made.bound <= 5e-6, "{}", made.bound);
    for (c, own) in made.curves.iter().zip([&low, &high]) {
        assert_eq!(c.cpts().len(), 9);
        let inner = &c.knots()[4..9];
        for (k, want) in inner.iter().zip([0.2, 0.3, shared, 0.7, 0.8]) {
            let within = if want == shared { 4e-7 + 1e-12 } else { 1e-12 };
            assert!((k - want).abs() <= within, "{inner:?}");
        }
        let off = certified_distance(own, c).unwrap();
        assert!(off <= 5e-6 + 1e-10, "{off:e}");
    }
}

/// The same with the rows' first joints shared, which is where the ends' speeds are read: C2
/// cubics with x = 100 t on the inner knots 0.2, 0.5, 0.8 and 0.2 + 8e-7, 0.4, 0.7, their first
/// joints both at m = 0.2 + 4e-7. A row whose first Bezier piece was w wide, its second point b =
/// w v / 3 from its first (v its speed at the start: x' = 100 and y' = 3 (y1 - y0) / w = 3 / w, up
/// or down), keeps that point as given, so it starts at |v| w / m there: 2e-6 of it slower in the
/// first row, faster in the second. On its own knots each starts at |v| again: 101.1185398 becomes
/// 101.1187421, and 101.1189354 becomes 101.1187332. The second point follows the union's first
/// knot: m as given, where both rows have the point w v / 3, and 0.2 on their own knots, where it
/// is 0.2 v / 3. The first row's (w = 0.2) stays, and the second row's comes back by 8e-7 |v| / 3
/// = 2.7e-5, along its tangent. The end points are the given ones bit for bit, and at the far end,
/// where no joint moved, the second point from the end stays within rounding. Of the near pair 0.2
/// is the union's first knot and is kept; 0.2 + 8e-7 goes (5e-7 off): nine points a row.
#[test]
fn rows_whose_first_joint_was_shared_start_at_their_own_speeds() {
    let (one, other, shared) = (0.2, 0.2 + 8e-7, 0.2 + 4e-7);
    let low = along_x([one, 0.5, 0.8], [0.0, 1.0, -1.0, 1.0, -1.0, 1.0, 0.0], 0.0);
    let high = along_x([other, 0.4, 0.7], [1.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0], 5.0);
    let mut given = [
        joint_moved(&low, one, shared),
        joint_moved(&high, other, shared),
    ];
    make_compatible_exact(&mut given).unwrap();
    let made = common_knots_within(&given, 5e-6, None).unwrap().unwrap();
    assert!(made.bound <= 5e-6, "{}", made.bound);
    // the speed at the start, from the first two points and the first inner knot
    let starts = |c: &Curve| 3.0 * dist_cpt_cpt(c.cpts()[1], c.cpts()[0]) / c.knots()[4];
    for ((c, g), w) in made.curves.iter().zip(&given).zip([one, other]) {
        let (p, q) = (c.cpts(), g.cpts());
        assert_eq!(p.len(), 9);
        let inner = &c.knots()[4..9];
        for (k, want) in inner.iter().zip([0.2, 0.4, 0.5, 0.7, 0.8]) {
            assert!((k - want).abs() <= 1e-12, "{inner:?}");
        }
        let own = (100.0 * 100.0 + 9.0 / (w * w)).sqrt();
        assert!((starts(g) - own * w / shared).abs() <= 1e-9);
        assert!((starts(c) - own).abs() <= 1e-9, "{}", starts(c));
        let moved = dist_cpt_cpt(p[1], q[1]);
        assert!((moved - own * (w - 0.2) / 3.0).abs() <= 1e-9, "{moved:e}");
        assert_eq!((p[0], p[8]), (q[0], q[q.len() - 1]));
        assert!(dist_cpt_cpt(p[7], q[q.len() - 2]) <= 1e-9);
    }
}

/// Two knots within 1e-6 of each other, which a loft would have shared, are not left on a surface:
/// C2 cubics with x = 100 t and one inner knot each, 0.5 and 0.5 + gap, both given at the middle
/// of the two. The speed jumps there by 100 · 2 gap (halves 0.5 wide, each gap / 2 longer or
/// shorter), so the knot is off by that times 0.5 / 6, over 1.3e-5, and stays full in place. On
/// their own knots the union has these two only, its first and its last, both kept: 4 + 2 = 6
/// points a row, fewer than the 4 + 3 given, each row its cubic within rounding. Only their
/// distance decides: 8e-7 apart there is no result, 1.2e-6 apart (each joint moved by 6e-7) both
/// stay.
#[test]
fn two_knots_a_loft_would_share_are_not_both_left() {
    let rows = |gap: f64| {
        let (one, other, shared) = (0.5, 0.5 + gap, 0.5 + gap / 2.0);
        let low = along_x([one], [0.0, 1.0, -1.0, 1.0, 0.0], 0.0);
        let high = along_x([other], [1.0, 0.0, 2.0, -1.0, 1.0], 5.0);
        [
            joint_moved(&low, one, shared),
            joint_moved(&high, other, shared),
        ]
    };
    for c in rows(8e-7) {
        assert_eq!(c.cpts().len(), 7);
        assert_eq!(c.remove_knot(0.5 + 4e-7, 1, 5e-6).unwrap().removed, 0);
    }
    assert_eq!(common_knots_within(&rows(8e-7), 5e-6, None).unwrap(), None);
    let made = common_knots_within(&rows(1.2e-6), 5e-6, None)
        .unwrap()
        .unwrap();
    assert!(made.bound <= 1e-10, "{}", made.bound);
    for c in &made.curves {
        assert_eq!(c.cpts().len(), 6);
        for (k, want) in c.knots()[4..6].iter().zip([0.5, 0.5 + 1.2e-6]) {
            assert!((k - want).abs() <= 1e-12, "{:?}", c.knots());
        }
    }
}

/// A jump of speed of a row's own gives no result: a cubic with x = 100 t in two pieces, whose
/// joint at 0.5 is moved to 0.6. The pieces still meet without a corner, but the knot that
/// carries the speed across is 0.5, a tenth of the row from the given one: pairing the rows by
/// that one would make another surface.
#[test]
fn a_row_whose_speed_jumps_gives_no_result() {
    let flat = [0.0, 1.0, -1.0, 1.0, -1.0, 1.0, 0.0];
    let jumps = joint_moved(&along_x([0.2, 0.5, 0.8], flat, 0.0), 0.5, 0.6);
    let given = [jumps, inserted(&arc(), &[0.25, 0.5, 0.75])];
    assert_eq!(common_knots_within(&given, 5e-6, None).unwrap(), None);
}

/// Two knots left closer than a surface keeps apart give no result: one cubic arc cut at 0.5,
/// at 0.5 + 4e-9 and at 0.5 + 8e-9, beside another cut at 0.5. The one between goes, the first
/// and the last stay, 8e-9 apart, under the 1.2e-8 a B-spline surface's knot fix-up spreads
/// distinct knots to: the face would be on other knots than the rows were certified on. Cut at
/// 0.5 + 8e-3 instead, the same rows come out on `0⁴, 0.5, 0.508, 1⁴`.
#[test]
fn knots_a_surface_would_move_give_no_result() {
    let rows = |gap: f64| {
        [
            inserted(&arc(), &[0.5, 0.5 + gap / 2.0, 0.5 + gap]),
            inserted(&arc(), &[0.5]),
        ]
    };
    assert_eq!(common_knots_within(&rows(8e-9), 1e-6, None).unwrap(), None);
    let made = common_knots_within(&rows(8e-3), 1e-6, None)
        .unwrap()
        .unwrap();
    for c in &made.curves {
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.5, 0.5 + 8e-3, 1.0, 1.0, 1.0, 1.0]
        );
    }
}

/// Nothing to gain or nothing proved gives no result: two rows whose union has only the two
/// kept knots (0.3 and 0.6), polynomial or on weights of 1, and a row with a weight that is not
/// positive. Fewer than two rows and a tolerance that is
/// not a positive number are refused.
#[test]
fn no_result_where_nothing_goes_and_refusals() {
    let two = [inserted(&arc(), &[0.3]), inserted(&arc(), &[0.6])];
    assert_eq!(common_knots_within(&two, 1e-6, None).unwrap(), None);
    let mut rational = two.clone();
    rational[1].non_rat_to_rat();
    assert_eq!(common_knots_within(&rational, 1e-6, None).unwrap(), None);
    for w in [0.0, -1.0, f64::NAN] {
        let cut = inserted(&quarter(10.0, 0.0), &[0.25, 0.5, 0.75]);
        let mut points = cut.cpts().to_vec();
        points[2].w = w;
        let bad = Curve::new(points, 2, cut.knots().to_vec()).unwrap();
        let given = [inserted(&arc(), &[0.3, 0.6]), bad];
        assert!(
            !matches!(common_knots_within(&given, 1e-6, None), Ok(Some(_))),
            "{w}"
        );
    }
    assert!(common_knots_within(&[arc()], 1e-6, None).is_err());
    for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(common_knots_within(&two, tol, None).is_err(), "{tol}");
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
            common_knots_within(&[good.clone(), bad.clone()], 1e-6, None).is_err(),
            "{knots:?}"
        );
        assert!(
            common_knots_within(&[bad, good.clone()], 1e-6, None).is_err(),
            "{knots:?}"
        );
    }
    // the same points on their own clamped vector are taken
    let clamped = with(&[0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0]);
    assert!(common_knots_within(&[good, clamped], 1e-6, None)
        .unwrap()
        .is_some());
}

/// The reduction stops wherever it is cancelled (`CodeRabbit` on #35144): two rows of one cubic
/// each, cut at 0.25, 0.5, 0.75 and at 0.3, 0.6. It polls once for each of the five knots it
/// smooths, once for each of the five knots of the union it bounds, and once for each of its four
/// removal steps (0.3, 0.5 and 0.6 go, then none is left), so 14 times at the least. Counting
/// changes nothing; cancelled at any one of its polls it stops there; and fuel for every poll is
/// enough, one unit less is not.
#[test]
fn the_reduction_stops_at_any_poll_and_charges_each() {
    let given = [
        inserted(&arc(), &[0.25, 0.5, 0.75]),
        inserted(&arc(), &[0.3, 0.6]),
    ];
    let within = |token: &CancelToken| common_knots_within(&given, 1e-6, Some(token));
    let counting = CancelToken::after_polls(u64::MAX);
    let made = within(&counting).unwrap();
    assert!(made.is_some());
    assert_eq!(made, common_knots_within(&given, 1e-6, None).unwrap());
    let polls = counting.polls().unwrap();
    assert!(polls >= 14, "{polls}");
    for n in 1..=polls {
        let token = CancelToken::after_polls(n);
        let r = within(&token);
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{n}: {r:?}");
        assert_eq!(token.polls(), Some(n));
    }
    assert_eq!(within(&CancelToken::with_fuel(polls)).unwrap(), made);
    let short = within(&CancelToken::with_fuel(polls - 1));
    assert!(
        matches!(short, Err(SolidError::OutOfFuel { .. })),
        "{short:?}"
    );
}

/// A row of 100,000 points is smoothed in as many steps as it has knots (`CodeRabbit` on #35144:
/// each knot's multiplicity took a scan of the whole vector). A cubic of 100,000 points has
/// 100,004 knots, 99,996 of them inside, here each once: their multiplicities take one read of
/// each of the 100,004, and the smoothing one poll for each inner knot, with nothing to thin.
/// Cancelled at the 50,000th, it stops there.
#[test]
fn a_row_of_100_000_points_is_smoothed_in_one_pass() {
    const POINTS: u32 = 100_000;
    const INNER: u32 = POINTS - 4;
    let mut u = vec![0.0; 4];
    u.extend((1..=INNER).map(|i| f64::from(i) / f64::from(INNER + 1)));
    u.extend([1.0; 4]);
    let pw = (0..POINTS)
        .map(|i| pt(f64::from(i), f64::from(i % 2), 0.0))
        .collect();
    let row = Curve::new(pw, 3, u).unwrap();

    let read = std::cell::Cell::new(0_u32);
    let knots = row.knots().iter().copied();
    let found = distinct(knots.inspect(|_| read.set(read.get() + 1)));
    assert_eq!(read.get(), 100_004);
    // (the two ends, four times each, are the other two)
    assert_eq!(found.len(), 99_998);
    assert_eq!((found[0].times, found[1].first), (4, 4));
    let inner = inner_knots(&row);
    assert_eq!(inner.len(), 99_996);
    assert!(inner.iter().all(|k| k.times == 1));

    let counting = CancelToken::after_polls(u64::MAX);
    let smooth = on_its_smoothness(&row, 1e-8, Some(&counting)).unwrap();
    assert!(smooth.is_some_and(|c| c.cpts() == row.cpts() && c.knots() == row.knots()));
    assert_eq!(counting.polls(), Some(99_996));
    let token = CancelToken::after_polls(50_000);
    let r = on_its_smoothness(&row, 1e-8, Some(&token));
    assert!(matches!(r, Err(SolidError::Cancelled { .. })));
    assert_eq!(token.polls(), Some(50_000));
}

/// A quarter of the circle of radius `r` about the z axis, at `z`: the rational quadratic Bezier
/// through (r, 0), (r, r) and (0, r) on the weights 1, cos 45° and 1.
fn quarter(r: f64, z: f64) -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let points = [[r, 0.0, 1.0], [r, r, w], [0.0, r, 1.0]];
    Curve::new(
        points
            .iter()
            .map(|&[x, y, w]| CPoint::weighted(Vec3::new(x, y, z), w))
            .collect(),
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )
    .unwrap()
}

/// Half of that circle as its two exact quarters: one rational quadratic whose knot 0.5 is full,
/// through (r, 0), (r, r), (0, r), (-r, r), (-r, 0). Both quarters run at the speed
/// 2 cos 45° r / 0.5 where they meet, along -x, but the weight falls to cos 45° on one side of the
/// joint and on the other: its slope jumps there, and with it the homogeneous curve's.
fn half(r: f64, z: f64) -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let points = [
        [r, 0.0, 1.0],
        [r, r, w],
        [0.0, r, 1.0],
        [-r, r, w],
        [-r, 0.0, 1.0],
    ];
    Curve::new(
        points
            .iter()
            .map(|&[x, y, w]| CPoint::weighted(Vec3::new(x, y, z), w))
            .collect(),
        2,
        vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
    )
    .unwrap()
}

/// The rows of `curves`' exact union.
fn exact_union(curves: &[Curve]) -> Vec<Curve> {
    let mut union = curves.to_vec();
    make_compatible_exact(&mut union).unwrap();
    union
}

/// The homogeneous point of `c` at `t`, a polynomial curve's on the weight 1: its homogeneous
/// points, and its weights as an x coordinate, each evaluated as a curve of its own.
fn homogeneous(c: &Curve, t: f64) -> [f64; 4] {
    let at = |of: fn(&CPoint) -> CPoint| {
        let points = c.cpts().iter().map(of).collect();
        Curve::new(points, c.degree(), c.knots().to_vec())
            .unwrap()
            .eval(t, Side::Left)
            .unwrap()
    };
    let p = at(|p| pt(p.x, p.y, p.z));
    let w = at(|p| pt(if p.w == NOW { 1.0 } else { p.w }, 0.0, 0.0));
    [p.x, p.y, p.z, w.x]
}

/// tangency-labs/solidcraft#35142: an exact arc beside a polynomial curve. A quarter circle of
/// radius 10 cut at 0.25, 0.5 and 0.75 and a cubic arc cut at 0.3 and 0.6: raised to degree 3
/// each is one homogeneous cubic over `[0, 1]`. The quadratic's knots are double once it is raised,
/// so the union is 0.25², 0.3, 0.5², 0.6, 0.75², 12 points a row. Every knot goes within rounding
/// but the first and the last: 8 points. The first two and last two are the union's bit for bit,
/// the arc's weights with them; the arc is still the circle, x² + y² = 100, and the polynomial row
/// still has no weights.
#[test]
fn an_arc_beside_a_polynomial_row_keeps_only_the_end_knots() {
    let given = [
        inserted(&quarter(10.0, 0.0), &[0.25, 0.5, 0.75]),
        inserted(&arc(), &[0.3, 0.6]),
    ];
    let made = common_knots_within(&given, 1e-9, None).unwrap().unwrap();
    assert!(made.bound <= 1e-9, "{:e}", made.bound);
    let union = exact_union(&given);
    assert_eq!(union[0].cpts().len(), 12);
    for c in &made.curves {
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.25, 0.25, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(c.cpts().len(), 8);
    }
    let (p, u) = (made.curves[0].cpts(), union[0].cpts());
    assert_eq!([p[0], p[1], p[6], p[7]], [u[0], u[1], u[10], u[11]]);
    assert_eq!((p[0].w, p[7].w), (1.0, 1.0));
    for i in 0..=40 {
        let [x, y, z, w] = homogeneous(&made.curves[0], f64::from(i) / 40.0);
        assert!(((x * x + y * y).sqrt() / w - 10.0).abs() <= 1e-9 && z.abs() <= 1e-9);
    }
    assert!(made.curves[1].cpts().iter().all(|p| p.w == NOW));
    let off = certified_distance(&made.curves[1], &arc()).unwrap();
    assert!(off <= 1e-9, "{off:e}");
}

/// A half circle of two quarters beside a cubic arc cut at 0.2, 0.3, 0.4, 0.6, 0.7 and 0.8. The
/// circle runs on smoothly at 0.5 but its weight turns there, so in homogeneous space the knot
/// stays, as full as the degree 3, and so do 0.4 and 0.6 beside it; 0.2 and 0.8 are the ends'
/// neighbours; 0.3 and 0.7 lie inside a polynomial piece of both rows and go. That leaves
/// 4 + 2 + 3 + 2 = 11 points a row where the union has 13. The point at the joint and the two
/// beside it are the union's bit for bit, in both rows, so nothing turns there: the circle's two
/// sides leave its top along x still.
#[test]
fn a_joint_the_weights_turn_at_stays_with_its_neighbours() {
    let given = [
        half(10.0, 0.0),
        inserted(&arc(), &[0.2, 0.3, 0.4, 0.6, 0.7, 0.8]),
    ];
    let made = common_knots_within(&given, 1e-9, None).unwrap().unwrap();
    assert!(made.bound <= 1e-9, "{:e}", made.bound);
    let union = exact_union(&given);
    assert_eq!(union[0].cpts().len(), 13);
    let knots = made.curves[0].knots();
    assert_eq!(knots.len(), 15);
    assert_eq!(knots[4..11], [0.2, 0.4, 0.5, 0.5, 0.5, 0.6, 0.8]);
    // 0.5 stands first at index 6 here and at 7 in the union: the curve passes the point before
    let (p, u) = (made.curves[0].cpts(), union[0].cpts());
    assert_eq!(p[4..7], u[5..8]);
    let top = p[5].to_euclid();
    assert!(top.x.abs() <= 1e-13 && (top.y - 10.0).abs() <= 1e-13);
    for q in [p[4], p[6]] {
        assert!((q.to_euclid().y - 10.0).abs() <= 1e-13);
    }
    let (p, u) = (made.curves[1].cpts(), union[1].cpts());
    for (p, u) in p[4..7].iter().zip(&u[5..8]) {
        assert_eq!(p.to_euclid(), u.to_euclid());
    }
}

/// How far the points of [`moving_rows`] are from curves without inner knots.
const OUT: f64 = 2e-8;

/// Two rows that move when a knot goes, by about [`OUT`]: a quarter circle cut at 0.2, 0.5 and 0.8
/// with a point and a weight changed, and a cubic along x with small waves on the inner knots 0.25,
/// 0.5 and 0.75. Their points reach about 60 mm from the middle of the two.
fn moving_rows() -> [Curve; 2] {
    let cut = inserted(&quarter(16.0, 0.0), &[0.2, 0.5, 0.8]);
    let mut points = cut.cpts().to_vec();
    points[2].x += OUT;
    points[3].w += OUT / 64.0;
    let low = Curve::new(points, 2, cut.knots().to_vec()).unwrap();
    let waves = [0.0, OUT, -OUT, OUT, -OUT, OUT, 0.0];
    [low, along_x([0.25, 0.5, 0.75], waves, 32.0)]
}

/// The bound holds in each row and between them, where taking the knots away costs something. The
/// quadratic row's knots are double once it is raised to degree 3, so the union is `0.2², 0.25,
/// 0.5², 0.75, 0.8²`, 12 points a row. Each change of 2e-8 is far within the tolerance of 5e-6, so
/// every knot may go but the first and the last: 8 points a row. The rows move by more than
/// rounding (1e-13 of their size). At 101 places along the rows and five between them, on three
/// scales of the second row's weights, the point of the ruled strip on the results is within the
/// bound of the one on the exact union.
#[test]
fn the_bound_of_rational_rows_holds_between_them() {
    let given = moving_rows();
    let made = common_knots_within(&given, 5e-6, None).unwrap().unwrap();
    assert!(made.bound <= 5e-6, "{:e}", made.bound);
    let union = exact_union(&given);
    assert_eq!(union[0].cpts().len(), 12);
    for c in &made.curves {
        assert_eq!(
            c.knots(),
            [0.0, 0.0, 0.0, 0.0, 0.2, 0.2, 0.8, 0.8, 1.0, 1.0, 1.0, 1.0]
        );
    }
    let strip = |rows: &[Curve], t: f64, s: f64, scale: f64| {
        let (a, b) = (homogeneous(&rows[0], t), homogeneous(&rows[1], t));
        let h: Vec<f64> = (0..4)
            .map(|i| a[i] * (1.0 - s) + b[i] * s * scale)
            .collect();
        Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])
    };
    let mut most = 0.0_f64;
    for i in 0..=100 {
        for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
            for scale in [0.5, 1.0, 4.0] {
                let t = f64::from(i) / 100.0;
                let d = strip(&made.curves, t, s, scale) - strip(&union, t, s, scale);
                most = most.max(d.length());
            }
        }
    }
    assert!(most <= made.bound, "{most:e} {:e}", made.bound);
    assert!(
        most > 1e-10,
        "the rows moved by more than rounding: {most:e}"
    );
}

/// What goes follows the rows' shape, not where they lie or their size: the rows of
/// [`moving_rows`], and the same 1024 mm away and four times as large at four times the
/// tolerance (each exact in binary but for rounding), come out on the same knots.
#[test]
fn rational_rows_keep_the_same_knots_elsewhere_and_larger() {
    let given = moving_rows();
    let made = common_knots_within(&given, 5e-6, None).unwrap().unwrap();
    let moved = given.each_ref().map(|c| {
        let points = c
            .cpts()
            .iter()
            .map(|p| {
                let w = if p.w == NOW { 1.0 } else { p.w };
                let [x, y, z] = [p.x, p.y, p.z].map(|v| 4.0 * v + 1024.0 * w);
                CPoint::new(x, y, z, p.w)
            })
            .collect();
        Curve::new(points, c.degree(), c.knots().to_vec()).unwrap()
    });
    let far = common_knots_within(&moved, 2e-5, None).unwrap().unwrap();
    assert_eq!(far.curves[0].knots(), made.curves[0].knots());
    assert!(far.bound <= 2e-5, "{:e}", far.bound);
}

/// The scale of a row's weights changes no point of its curve, and so not what goes: with the
/// arc's weights a thousandth of what they were the same knots stay, where a tolerance spent by the
/// smallest weight of all the rows would be a thousandth. On weights 2⁻¹⁰ of what they were every
/// step runs on the same numbers, so the rows and the bound are the same bit for bit, the scale
/// put back.
#[test]
fn the_scale_of_a_rows_weights_changes_nothing_that_goes() {
    let rows = moving_rows();
    let made = common_knots_within(&rows, 2e-5, None).unwrap().unwrap();
    let scaled = |by: f64| {
        let mut rows = rows.clone();
        for row in rows.iter_mut().filter(|r| r.is_rational()) {
            row.constant_multiply_4d(by);
        }
        common_knots_within(&rows, 2e-5, None).unwrap().unwrap()
    };
    let small = scaled(0.001);
    assert_eq!(small.curves[0].knots(), made.curves[0].knots());
    assert!(small.bound <= 2e-5, "{:e}", small.bound);

    let mut same = scaled(1.0 / 1024.0);
    assert_eq!(same.bound.to_bits(), made.bound.to_bits());
    for row in same.curves.iter_mut().filter(|r| r.is_rational()) {
        row.constant_multiply_4d(1024.0);
    }
    assert_eq!(same.curves, made.curves);
}

/// The reduction of rational rows stops wherever it is cancelled, too.
#[test]
fn the_reduction_of_rational_rows_stops_at_any_poll() {
    let given = [
        half(10.0, 0.0),
        inserted(&arc(), &[0.2, 0.3, 0.4, 0.6, 0.7, 0.8]),
    ];
    let counting = CancelToken::after_polls(u64::MAX);
    let made = common_knots_within(&given, 1e-9, Some(&counting)).unwrap();
    assert_eq!(made, common_knots_within(&given, 1e-9, None).unwrap());
    let polls = counting.polls().unwrap();
    // each of the 1 + 6 knots thinned, the exact union, the union, the two rows, the
    // certificate's two rows, and the removal along the union once at the least
    assert!(polls >= 14, "{polls}");
    for n in 1..=polls {
        let r = common_knots_within(&given, 1e-9, Some(&CancelToken::after_polls(n)));
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{n}: {r:?}");
    }
}

/// Two rows whose reduction keeps to the tolerance but is not proved to on the first try: C2
/// cubics along x with the heights 2 sin(2πt) at their knots' averages t, on 60 and on 45 even
/// spans, 63 and 48 points. Their knots meet at the fifteenths, so the union has 59 + 44 - 14 = 89
/// inner knots and 93 points a row. A removal that spends the 5e-6 allowed leaves rows whose
/// Bezier points are farther than that from the given ones' (6.2e-6 in a model of these steps), so
/// it proves nothing, and the rows were given up with all 93. Made again on less, it is proved.
#[test]
fn a_removal_the_certificate_does_not_prove_is_made_again_on_less() {
    let wave = |spans: u32, z: f64| {
        let mut u = vec![0.0; 4];
        u.extend((1..spans).map(|i| f64::from(i) / f64::from(spans)));
        u.extend([1.0; 4]);
        let points: Vec<[f64; 3]> = u[1..u.len() - 1]
            .windows(3)
            .map(|k| {
                let t = (k[0] + k[1] + k[2]) / 3.0;
                let turn = std::f64::consts::TAU * t;
                [100.0 * t, 2.0 * crate::math::det::sin(turn), z]
            })
            .collect();
        curve(&points, 3, &u)
    };
    let rows = [wave(60, 0.0), wave(45, 10.0)];
    let mut union = rows.to_vec();
    make_compatible_exact(&mut union).unwrap();
    assert_eq!(union[0].cpts().len(), 93);

    let made = common_knots_within(&rows, 5e-6, None).unwrap().unwrap();
    assert!(made.bound <= 5e-6, "{}", made.bound);
    for (c, given) in made.curves.iter().zip(&rows) {
        assert!(c.cpts().len() < 93, "{} points", c.cpts().len());
        assert_eq!(c.knots(), made.curves[0].knots());
        assert!(certified_distance(given, c).unwrap() <= 5e-6);
    }
}

/// What the next removal may spend: nine tenths of the share the bound was past the tolerance by.
/// Bounds of twice the tolerance bring 1 down to 0.45, 0.2025 and 0.091125, and after four of them
/// there is no result; the first bound within the tolerance is taken, on it included; and rows
/// that are no result are not tried again.
#[test]
fn a_removal_is_made_again_four_times_at_the_most() {
    let of = |bound: f64| {
        Ok(Reduction::Made(CommonKnots {
            curves: Vec::new(),
            bound,
        }))
    };
    let mut spent = Vec::new();
    let r = within_the_certificate(1.0, 0.5, |spend| {
        spent.push(spend);
        of(1.0)
    });
    assert_eq!(r.unwrap(), None);
    assert_eq!(spent.len(), 4);
    for (got, want) in spent.iter().zip([1.0, 0.45, 0.2025, 0.091_125]) {
        assert!((got - want).abs() < 1e-15, "{spent:?}");
    }
    let mut bounds = [1.0, 0.5].into_iter();
    let r = within_the_certificate(1.0, 0.5, |_| of(bounds.next().unwrap()));
    assert_eq!(r.unwrap().map(|made| made.bound), Some(0.5));
    let mut tries = 0;
    let r = within_the_certificate(1.0, 0.5, |_| {
        tries += 1;
        Ok(Reduction::Nothing)
    });
    assert_eq!((r.unwrap(), tries), (None, 1));
}
