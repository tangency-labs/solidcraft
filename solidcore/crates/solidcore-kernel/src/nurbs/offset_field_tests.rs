use super::*;
use crate::nurbs::knots::Side;

/// A wing-like panel: a bicubic sheet, 7 x 7 points, swept along y (span) with an airfoil-like
/// camber across x (chord) that thins and twists toward the tip, on non-uniform knots each way.
fn wing() -> Surface {
    let (rows, cols) = (7_i32, 7_i32);
    let net: Vec<Vec<CPoint>> = (0..rows)
        .map(|i| {
            let chord = f64::from(i) / f64::from(rows - 1);
            (0..cols)
                .map(|j| {
                    let span = f64::from(j) / f64::from(cols - 1);
                    let scale = 1.0 - 0.45 * span;
                    let camber = 0.12 * crate::math::det::sin(std::f64::consts::PI * chord) * scale;
                    let twist = 0.08 * span * (chord - 0.3);
                    CPoint::new(
                        100.0 * chord * scale + 20.0 * span,
                        300.0 * span,
                        100.0 * (camber + twist),
                        NOW,
                    )
                })
                .collect()
        })
        .collect();
    let u = vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.45, 0.7, 1.0, 1.0, 1.0, 1.0];
    let v = vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0];
    Surface::new(net, 3, 3, u, v).unwrap()
}

fn at(s: &Surface, u: f64, v: f64) -> Vec3 {
    s.eval(u, v, Side::Left, Side::Left).unwrap()
}

/// Derivatives up to `order` each way at `(u, v)`.
fn derivs(s: &Surface, u: f64, v: f64, order: usize) -> Vec<Vec<Vec3>> {
    s.derivs(u, v, Side::Left, Side::Left, false, order, order)
        .unwrap()
}

fn grid() -> impl Iterator<Item = (f64, f64)> {
    (0..=10).flat_map(|a| (0..=10).map(move |b| (f64::from(a) / 10.0, f64::from(b) / 10.0)))
}

/// A displacement of the inner points: a bump of up to 6 mm, mostly along z.
fn bump(s: &Surface, locks: Locks) -> Vec<((usize, usize), Vec3)> {
    let (rows, cols) = (s.n() + 1, s.m() + 1);
    let mut moves = Vec::new();
    for i in 0..rows {
        for j in 0..cols {
            if !locks.holds((i, j), (rows, cols)) {
                let k = [0.0, 1.0, 2.0, 3.0, 4.0]
                    .get((i * 7 + j * 3) % 5)
                    .copied()
                    .unwrap_or(0.0);
                moves.push(((i, j), Vec3::new(0.4 * k, -0.3, 6.0 - k)));
            }
        }
    }
    moves
}

#[test]
fn a_field_made_on_a_surface_gives_back_its_moved_net_exactly() {
    let s = wing();
    let moves = vec![
        ((3, 2), Vec3::new(0.0, 0.0, 5.0)),
        ((2, 1), Vec3::new(1.0, -2.0, 0.5)),
    ];
    let field = OffsetField::from_moves(&s, &moves, Locks::default()).unwrap();
    let out = field.apply(&s).unwrap();
    assert_eq!(
        (out.n(), out.m(), out.p(), out.q()),
        (s.n(), s.m(), s.p(), s.q()),
        "no knot or degree is added"
    );
    assert_eq!(out.u_knots().get(..=out.r()), s.u_knots().get(..=s.r()));
    for i in 0..=s.n() {
        for j in 0..=s.m() {
            let (a, b) = (s.cpt(i, j).unwrap(), out.cpt(i, j).unwrap());
            let by = moves
                .iter()
                .filter(|(at, _)| *at == (i, j))
                .fold(Vec3::new(0.0, 0.0, 0.0), |acc, (_, d)| acc + *d);
            assert!(
                (b.x - a.x - by.x).abs() < 1e-12
                    && (b.y - a.y - by.y).abs() < 1e-12
                    && (b.z - a.z - by.z).abs() < 1e-12,
                "({i}, {j})"
            );
        }
    }
}

/// The field follows the surface when the surface's own net changes upstream: applied to the
/// surface refined and raised (another net, the same shape) and to the surface moved and
/// re-parametrised, the result is still `S(u, v) + D(u, v)` at every point.
#[test]
fn a_field_follows_the_surface_after_its_net_changes_upstream() {
    let s = wing();
    let field =
        OffsetField::from_moves(&s, &bump(&s, Locks::all(Lock::G0)), Locks::all(Lock::G0)).unwrap();
    let displaced = field.apply(&s).unwrap();
    // The same shape on another net: extra knots both ways, one degree higher in v.
    let other = insert_knots(&s, &[0.33, 0.8], Direction::U).unwrap();
    let other = elevate_degree(&other, 1, Direction::V).unwrap();
    let again = field.apply(&other).unwrap();
    for (u, v) in grid() {
        assert!(
            at(&again, u, v).distance(at(&displaced, u, v)) < 1e-9,
            "({u}, {v})"
        );
    }
    // A changed shape upstream (a point of the surface moved) on another parameter box: the
    // field is added in that box's own normalised parameters.
    let mut moved = s.clone();
    moved.cpt_mut(4, 3).unwrap().z += 9.0;
    moved
        .reparam_to_interval(
            crate::nurbs::geom::Rectangle {
                ul: 2.0,
                ur: 7.0,
                vb: -1.0,
                vt: 3.0,
            },
            Direction::UV,
        )
        .unwrap();
    let field_alone = field.surface_over([0.0, 1.0], [0.0, 1.0]).unwrap();
    let out = field.apply(&moved).unwrap();
    for (a, b) in grid() {
        let (u, v) = (2.0 + 5.0 * a, -1.0 + 4.0 * b);
        let expected = at(&moved, u, v) + at(&field_alone, a, b);
        assert!(at(&out, u, v).distance(expected) < 1e-9, "({a}, {b})");
    }
}

/// A field added to the same surface on other knots, by hand. The surface is degree 2 along u
/// with the points (0, ·, 0), (5, ·, 4), (10, ·, 0), so x = 10u and z = 8u(1 - u), and linear
/// along v with y = 20v. The field moves the first row by -1 in x, so D = (-(1 - u)^2, 0, 0).
/// With a knot put in at u = 0.5 and v raised to degree 2 the surface is the same on another
/// net, and the sum is (10u - (1 - u)^2, 20v, 8u(1 - u)) at every point.
#[test]
fn a_field_and_a_surface_on_other_knots_add_point_by_point() {
    let net: Vec<Vec<CPoint>> = [(0.0, 0.0), (5.0, 4.0), (10.0, 0.0)]
        .iter()
        .map(|&(x, z)| {
            [0.0, 20.0]
                .iter()
                .map(|&y| CPoint::new(x, y, z, NOW))
                .collect()
        })
        .collect();
    let s = Surface::new(
        net,
        2,
        1,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let by = Vec3::new(-1.0, 0.0, 0.0);
    let field =
        OffsetField::from_moves(&s, &[((0, 0), by), ((0, 1), by)], Locks::default()).unwrap();
    let other = insert_knots(&s, &[0.5], Direction::U).unwrap();
    let other = elevate_degree(&other, 1, Direction::V).unwrap();
    assert!(!field.on_net(&other));
    let out = field.apply(&other).unwrap();
    for (u, v) in grid() {
        let expected = Vec3::new(
            10.0 * u - (1.0 - u) * (1.0 - u),
            20.0 * v,
            8.0 * u * (1.0 - u),
        );
        assert!(at(&out, u, v).distance(expected) < 1e-12, "({u}, {v})");
    }
}

/// Locked sides keep the surface's boundary curves and its continuity with the faces beyond
/// them: with every side held to G2, the edges, the cross-boundary tangents and the second
/// cross-boundary derivatives are unchanged along all four sides, while the inside moved.
#[test]
fn a_wing_edited_with_g2_locked_sides_keeps_its_border_continuity() {
    let s = wing();
    let locks = Locks::all(Lock::G2);
    let out = OffsetField::from_moves(&s, &bump(&s, locks), locks)
        .unwrap()
        .apply(&s)
        .unwrap();
    assert!(
        at(&out, 0.5, 0.5).distance(at(&s, 0.5, 0.5)) > 1.0,
        "the inside moved"
    );
    for t in (0..=20).map(|k| f64::from(k) / 20.0) {
        for (u, v) in [(0.0, t), (1.0, t), (t, 0.0), (t, 1.0)] {
            let (a, b) = (derivs(&s, u, v, 2), derivs(&out, u, v, 2));
            for k in 0..=2 {
                for l in 0..=2 {
                    // Along a u side the v derivatives stay (and u derivatives to G2); the same
                    // the other way: every derivative to order 2 each way is the surface's.
                    let scale = 1.0 + a[k][l].length();
                    assert!(
                        a[k][l].distance(b[k][l]) < 1e-9 * scale,
                        "d{k}{l} at ({u}, {v}): {:?} vs {:?}",
                        a[k][l],
                        b[k][l]
                    );
                }
            }
        }
    }
}

/// A G1 lock keeps the boundary and its tangents but lets curvature across it change; a G0 lock
/// keeps only the boundary.
#[test]
fn each_lock_keeps_its_own_order_and_no_more() {
    let s = wing();
    for (lock, kept) in [(Lock::G0, 0), (Lock::G1, 1)] {
        let locks = Locks {
            u_min: lock,
            ..Locks::default()
        };
        let out = OffsetField::from_moves(&s, &bump(&s, locks), locks)
            .unwrap()
            .apply(&s)
            .unwrap();
        let mut changed_next = false;
        for v in (0..=20).map(|k| f64::from(k) / 20.0) {
            let (a, b) = (derivs(&s, 0.0, v, 2), derivs(&out, 0.0, v, 2));
            for k in 0..=kept {
                assert!(
                    a[k][0].distance(b[k][0]) < 1e-9 * (1.0 + a[k][0].length()),
                    "{lock:?}: d{k}0 at v = {v}"
                );
            }
            changed_next |= a[kept + 1][0].distance(b[kept + 1][0]) > 1e-6;
        }
        assert!(changed_next, "{lock:?} holds only its own order");
    }
}

#[test]
fn moves_of_held_points_rational_surfaces_and_bad_input_are_refused() {
    let s = wing();
    let locks = Locks::all(Lock::G1);
    for at in [
        (0, 2),
        (1, 2),
        (6, 2),
        (5, 2),
        (3, 0),
        (3, 1),
        (3, 6),
        (3, 5),
    ] {
        assert!(
            OffsetField::from_moves(&s, &[(at, Vec3::new(0.0, 0.0, 1.0))], locks).is_err(),
            "{at:?} is held"
        );
    }
    assert!(OffsetField::from_moves(&s, &[((3, 3), Vec3::new(0.0, 0.0, 1.0))], locks).is_ok());
    assert!(
        OffsetField::from_moves(&s, &[((7, 0), Vec3::new(0.0, 0.0, 1.0))], Locks::default())
            .is_err(),
        "outside the net"
    );
    assert!(OffsetField::from_moves(
        &s,
        &[((3, 2), Vec3::new(f64::NAN, 0.0, 1.0))],
        Locks::default()
    )
    .is_err());
    // A rational surface takes a field only on the net it was made on: here the wing's net
    // refined once along u, so its counts differ.
    let mut rational = s.clone();
    rational.non_rat_to_rat();
    let refined = insert_knots(&rational, &[0.6], Direction::U).unwrap();
    let field = OffsetField::from_moves(
        &rational,
        &[((3, 2), Vec3::new(0.0, 0.0, 1.0))],
        Locks::default(),
    )
    .unwrap();
    assert!(field.apply(&refined).is_err(), "another net");
    let field =
        OffsetField::from_moves(&s, &[((3, 2), Vec3::new(0.0, 0.0, 1.0))], Locks::default())
            .unwrap();
    let mut broken = field.clone();
    broken.u_knots.pop();
    assert!(
        broken.apply(&s).is_err(),
        "a net that does not match its knots"
    );
    assert!(OffsetField::from_moves(&s, &[], Locks::default())
        .unwrap()
        .is_zero());
}

/// A quarter of a cylinder of radius 10 and height 20 on its exact rational form (degree 2 round,
/// 1 along the axis). Its top row moved out from the axis by half the radius is exactly a quarter
/// of a cone's rim of radius 15: each control point moved, its weight kept, so the rim is still a
/// circle; the bottom row is where it was, and the sides read back: the rim and the two straight sides moved.
#[test]
fn a_rational_net_takes_its_points_moved_with_their_weights() {
    let (r, h, k) = (10.0, 20.0, 1.5);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let round = [(r, 0.0, 1.0), (r, r, w), (0.0, r, 1.0)];
    let net: Vec<Vec<CPoint>> = round
        .iter()
        .map(|&(x, y, wt)| {
            (0..2)
                .map(|j| CPoint::weighted(Vec3::new(x, y, h * f64::from(j)), wt))
                .collect()
        })
        .collect();
    let s = Surface::new(
        net,
        2,
        1,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    assert!(s.is_rational());
    let moves: Vec<((usize, usize), Vec3)> = round
        .iter()
        .enumerate()
        .map(|(i, &(x, y, _))| ((i, 1), Vec3::new((k - 1.0) * x, (k - 1.0) * y, 0.0)))
        .collect();
    let field = OffsetField::from_moves(
        &s,
        &moves,
        Locks {
            v_min: Lock::G0,
            ..Locks::default()
        },
    )
    .unwrap();
    assert!(field.on_net(&s));
    let edited = field.apply(&s).unwrap();
    assert!(edited.is_rational());
    for i in 0..=20 {
        let u = f64::from(i) / 20.0;
        let (bottom, top) = (at(&edited, u, 0.0), at(&edited, u, 1.0));
        let r2 = |p: Vec3| p.x * p.x + p.y * p.y;
        assert!(
            (r2(bottom) - r * r).abs() < 1e-10 && bottom.z.abs() < 1e-12,
            "{bottom:?}"
        );
        assert!(
            (r2(top) - k * k * r * r).abs() < 1e-10 && (top.z - h).abs() < 1e-12,
            "{top:?}"
        );
        let was = at(&s, u, 1.0);
        assert!(
            (top.x - k * was.x).abs() < 1e-12 && (top.y - k * was.y).abs() < 1e-12,
            "the rim scaled about the axis"
        );
    }
    // The two straight sides lean out with the rim; the bottom stays.
    assert_eq!(moved_sides(&s, &edited).unwrap(), [true, true, false, true]);
}

/// Points added to a field by their weights are the field of all the moves made at once, a point
/// named twice by both weights; a point past the net and a number that is not finite are refused.
#[test]
fn weighted_points_add_to_a_field_as_their_moves() {
    let s = wing();
    let (first, by) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, -4.0, 8.0));
    let kept = OffsetField::from_moves(&s, &[((2, 3), first)], Locks::default()).unwrap();
    let sum = kept
        .plus(&[((2, 3), 0.5), ((4, 4), 1.0), ((4, 4), 0.25)], by)
        .unwrap();
    let at_once = OffsetField::from_moves(
        &s,
        &[((2, 3), first + by * 0.5), ((4, 4), by * 1.25)],
        Locks::default(),
    )
    .unwrap();
    assert_eq!(sum, at_once);
    assert_eq!(kept.plus(&[], by).unwrap(), kept, "no points, no change");
    assert!(kept.plus(&[((7, 0), 1.0)], by).is_err(), "seven rows");
    assert!(kept.plus(&[((0, 0), f64::NAN)], by).is_err());
    assert!(kept
        .plus(&[((0, 0), 1.0)], Vec3::new(f64::INFINITY, 0.0, 0.0))
        .is_err());
}
