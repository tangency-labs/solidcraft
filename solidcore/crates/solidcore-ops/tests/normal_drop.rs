//! Curves dropped onto a face square to it, and a curve's record form: a line above a box's top
//! drops to its foot, a line beside a cylinder drops onto its wall at the radius, a curve over
//! nothing of the face is refused, and a rational quarter circle comes back as a rational
//! spline of homogeneous points.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use solidcore::math::det;
use solidcore_ops::sweep::{drop_curves, drop_path, Curve, DroppedPath};
use solidcore_ops::{
    make_box, make_cone, make_cylinder, make_sphere, make_torus, Body, Error, Order,
};
use solidcore_record::brep::Curve as RecordCurve;

/// The record face of `body` whose area's centroid is at `z` (a box's top), or its one face
/// that is not flat (a cylinder's wall) when `z` is `None`.
fn face(body: &Body, order: &Order, z: Option<f64>) -> usize {
    (0..order.faces.len())
        .find(|&f| match z {
            Some(z) => (body.face_centroid(order, f, 1e-9).unwrap().centroid[2] - z).abs() < 1e-6,
            None => body.face_plane_normal(order, f).unwrap().is_none(),
        })
        .unwrap()
}

/// The control points of a dropped NURBS, made Euclidean.
fn points(c: &Curve) -> Vec<[f64; 3]> {
    let Curve::Nurbs { points, .. } = c else {
        panic!("not a NURBS: {c:?}")
    };
    points
        .iter()
        .map(|p| [p[0] / p[3], p[1] / p[3], p[2] / p[3]])
        .collect()
}

#[test]
fn a_line_above_a_box_drops_to_its_foot_on_the_top() {
    let cube = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, order) = cube.to_record().unwrap();
    let top = face(&cube, &order, Some(10.0));
    let line = Curve::Line {
        start: [2.0, 5.0, 15.0],
        end: [8.0, 5.0, 15.0],
    };
    let dropped = drop_curves(&cube, &order, top, &[line], 1e-6).unwrap();
    assert_eq!(dropped.len(), 1);
    let p = points(&dropped[0].0);
    // the drop may run either way along the line: each end lands on one of the curve's ends
    let ends = [p[0], p[p.len() - 1]];
    for want in [[2.0, 5.0, 10.0], [8.0, 5.0, 10.0]] {
        assert!(
            ends.iter()
                .any(|e| (0..3).all(|k| (e[k] - want[k]).abs() < 1e-6)),
            "{want:?} in {p:?}"
        );
    }
    for q in &p {
        assert!((q[2] - 10.0).abs() < 1e-6, "on the top: {q:?}");
    }
}

#[test]
fn a_line_beside_a_cylinder_drops_onto_its_wall_at_the_radius() {
    let can = make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let (_, order) = can.to_record().unwrap();
    let wall = face(&can, &order, None);
    let line = Curve::Line {
        start: [8.0, 0.0, 2.0],
        end: [8.0, 0.0, 18.0],
    };
    let dropped = drop_curves(&can, &order, wall, &[line], 1e-6).unwrap();
    assert!(!dropped.is_empty());
    for (c, _) in &dropped {
        for q in points(c) {
            let r2 = q[0] * q[0] + q[1] * q[1];
            assert!((r2 - 25.0).abs() < 1e-5, "at the radius: {q:?}");
            assert!(
                q[1].abs() < 1e-6,
                "square to the wall, in the line's plane: {q:?}"
            );
        }
    }
}

#[test]
fn a_curve_over_nothing_of_the_face_is_refused() {
    let cube = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, order) = cube.to_record().unwrap();
    let top = face(&cube, &order, Some(10.0));
    let far = Curve::Line {
        start: [50.0, 5.0, 15.0],
        end: [60.0, 5.0, 15.0],
    };
    assert_eq!(
        drop_curves(&cube, &order, top, &[far], 1e-6).err(),
        Some(Error::Empty)
    );
    let line = Curve::Line {
        start: [2.0, 5.0, 15.0],
        end: [8.0, 5.0, 15.0],
    };
    assert_eq!(
        drop_curves(&cube, &order, 99, &[line], 1e-6).err(),
        Some(Error::Argument)
    );
}

/// A path partly beside a box's top runs off it, whether the drop gives the part that is over the
/// top (a line) or nothing at all (a circle past the edge, #35035); one wholly beside it is empty
/// as before, and one that leaves by 0.02 between two of the places looked at is found too.
#[test]
fn a_path_partly_beside_the_face_runs_off_it() {
    let cube = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
    let (_, order) = cube.to_record().unwrap();
    let top = face(&cube, &order, Some(10.0));
    let line = |start: f64, end: f64| Curve::Line {
        start: [start, 5.0, 15.0],
        end: [end, 5.0, 15.0],
    };
    let circle = |x: f64, radius: f64| Curve::Arc {
        center: [x, 20.0, 15.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    let made = |c: Curve| drop_path(&cube, &order, top, &[c], 1e-5);
    assert_eq!(made(line(30.0, 60.0)), Ok(DroppedPath::RunsOff));
    assert_eq!(made(circle(39.836, 4.152)), Ok(DroppedPath::RunsOff));
    assert_eq!(made(line(50.0, 60.0)), Err(Error::Empty));
    // a line square to the top drops to a point, which is no curve
    let square = Curve::Line {
        start: [20.0, 20.0, 15.0],
        end: [20.0, 20.0, 25.0],
    };
    assert_eq!(made(square), Err(Error::Empty));
    assert!(matches!(made(circle(20.0, 8.0)), Ok(DroppedPath::Whole(_))));
    assert!(matches!(
        made(circle(30.0, 9.99)),
        Ok(DroppedPath::Whole(_))
    ));
    // its easternmost point turned a sixty-fourth of the circle, midway between two places
    let past = Curve::Arc {
        center: [30.0, 20.0, 15.0],
        axis: [0.0, 0.0, 1.0],
        reference: [0.995_184_726_672_196_9, 0.098_017_140_329_560_6, 0.0],
        radius: 10.02,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    assert_eq!(made(past), Ok(DroppedPath::RunsOff));
}

/// A quarter circle of radius 10 as a rational quadratic: its record is the rational spline of
/// the same knots and homogeneous points (each point times its weight).
#[test]
fn a_rational_quarter_circle_comes_back_as_a_rational_spline() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let arc = Curve::Nurbs {
        degree: 2,
        points: vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0, 10.0, 0.0, w],
            [0.0, 10.0, 0.0, 1.0],
        ],
        knots: knots.clone(),
    };
    let r = arc.to_record().unwrap();
    let RecordCurve::RationalSpline {
        knots: got,
        homogeneous,
    } = &r.curve
    else {
        panic!("not a rational spline: {r:?}")
    };
    assert_eq!(got, &knots);
    let want = [
        [10.0, 0.0, 0.0, 1.0],
        [10.0 * w, 10.0 * w, 0.0, w],
        [0.0, 10.0, 0.0, 1.0],
    ];
    for (g, w) in homogeneous.iter().zip(want) {
        assert!(
            (0..4).all(|k| (g[k] - w[k]).abs() < 1e-12),
            "{homogeneous:?}"
        );
    }
    assert_eq!(r.interval, [0.0, 1.0]);
    assert!(r.nurbs.is_none());
    // a plain line is a line
    let line = Curve::Line {
        start: [0.0; 3],
        end: [1.0, 2.0, 3.0],
    };
    assert!(matches!(
        line.to_record().unwrap().curve,
        RecordCurve::Line { .. }
    ));
}

/// Issue #20836: dropping curves across a closed cylinder wall's seam (the ruling at
/// x = 10, y = 0) produces two pieces meeting on the seam — both when a curve's knot
/// falls on the seam (the slot's semicircular ends) and when the crossing lies strictly
/// inside a single span (a straight horizontal line or an offset arc). Cutting the
/// closed cylinder wall with the dropped slot gives the closed-form area
/// `32 R atan(a / d) + 2 pi R (sqrt(a^2 + d^2) - d)`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form test oracle, not ops computing geometry
fn curves_crossing_a_closed_cylinders_seam_drop_as_two_pieces_and_cut() {
    use solidcore_ops::trim::split_face_by_curves;
    use std::f64::consts::PI;

    let (r, a, d, tol) = (10.0_f64, 3.0_f64, 20.0_f64, 1e-6_f64);
    let can = make_cylinder([0.0; 3], r, 40.0).unwrap();
    let (_, order) = can.to_record().unwrap();
    let wall = face(&can, &order, None);

    // A single-span horizontal line crossing the seam at y = 0, z = 20.
    let chord = Curve::Line {
        start: [d, -a, 20.0],
        end: [d, a, 20.0],
    };
    let dropped_chord = drop_curves(&can, &order, wall, &[chord], tol).unwrap();
    assert_eq!(
        dropped_chord.len(),
        2,
        "line across seam drops as two pieces"
    );
    for (c, _) in &dropped_chord {
        let p = points(c);
        for q in [p[0], p[p.len() - 1]] {
            let rad = det::hypot(q[0], q[1]);
            assert!((rad - r).abs() < 1e-5, "endpoint on cylinder: {q:?}");
        }
        for q in &p {
            assert!((q[2] - 20.0).abs() < 1e-5, "at z = 20: {q:?}");
        }
    }
    let seam_hit = |c: &Curve, z: f64| {
        let p = points(c);
        [p[0], p[p.len() - 1]]
            .into_iter()
            .any(|q| (q[0] - r).abs() < 1e-5 && q[1].abs() < 1e-5 && (q[2] - z).abs() < 1e-5)
    };
    assert!(
        dropped_chord.iter().all(|(c, _)| seam_hit(c, 20.0)),
        "both pieces of the chord end on the seam"
    );
    // The two non-seam endpoints must match the radial projections of [d, -a, 20] and [d, a, 20]
    // (one each, order-independently), ruling out duplicated single-side pieces.
    let hyp = det::hypot(d, a);
    let want_neg = [r * d / hyp, -r * a / hyp, 20.0];
    let want_pos = [r * d / hyp, r * a / hyp, 20.0];
    let near = |p: [f64; 3], q: [f64; 3]| {
        (p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5 && (p[2] - q[2]).abs() < 1e-5
    };
    let mut non_seam_ends = Vec::with_capacity(2);
    for (c, _) in &dropped_chord {
        let p = points(c);
        let (a_end, b_end) = (p[0], p[p.len() - 1]);
        let other = if near(a_end, [r, 0.0, 20.0]) {
            b_end
        } else {
            a_end
        };
        non_seam_ends.push(other);
    }
    assert!(
        (near(non_seam_ends[0], want_neg) && near(non_seam_ends[1], want_pos))
            || (near(non_seam_ends[0], want_pos) && near(non_seam_ends[1], want_neg)),
        "chord non-seam endpoints must span both sides of seam: got {non_seam_ends:?}, want {want_neg:?} and {want_pos:?}"
    );

    // Slot facing +x across the seam (the repro of issue #20836): two straight sides at
    // y = +-3 and two semicircular ends about (20, 0, 12) and (20, 0, 28).
    let slot_facing = |n: [f64; 2]| {
        let at = |s: f64, z: f64| [n[0] * d + n[1] * s, n[1] * d - n[0] * s, z];
        let end = |z: f64, start: f64| Curve::Arc {
            center: at(0.0, z),
            axis: [-n[0], -n[1], 0.0],
            reference: [n[1], -n[0], 0.0],
            radius: a,
            start,
            end: start + PI,
        };
        [
            Curve::Line {
                start: at(a, 12.0),
                end: at(a, 28.0),
            },
            end(28.0, 0.0),
            Curve::Line {
                start: at(-a, 28.0),
                end: at(-a, 12.0),
            },
            end(12.0, PI),
        ]
    };

    let slot_x = slot_facing([1.0, 0.0]);
    // Each round end crosses the seam and drops as two pieces ending on the seam.
    for (idx, z_seam) in [(1, 28.0 + a), (3, 12.0 - a)] {
        let pieces = drop_curves(&can, &order, wall, &[slot_x[idx].clone()], tol).unwrap();
        assert_eq!(pieces.len(), 2, "round end {idx} drops as two pieces");
        assert!(
            pieces.iter().all(|(c, _)| seam_hit(c, z_seam)),
            "both pieces of round end {idx} end on the seam at z = {z_seam}"
        );
    }

    // Closed-form area of the slot dropped square onto the cylinder.
    let want_inside = 32.0 * r * det::atan(a / d) + 2.0 * PI * r * ((a * a + d * d).sqrt() - d);
    let area_bound = tol * 2.0 * PI * a;
    for n in [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]] {
        let curves: Vec<Curve> = drop_curves(&can, &order, wall, &slot_facing(n), tol)
            .unwrap()
            .into_iter()
            .map(|(c, _)| c)
            .collect();
        let (cut, regions) = split_face_by_curves(&can, &order, wall, &curves, tol).unwrap();
        let (_, cut_order) = cut.to_record().unwrap();
        let mut areas: Vec<f64> = regions
            .iter()
            .map(|reg| cut.face_area(&cut_order, reg.face, 1e-8).unwrap())
            .collect();
        areas.sort_by(f64::total_cmp);
        let inside_area = if n == [1.0, 0.0] {
            // Crossing the seam splits the slot along the cylinder's seam edge into two
            // symmetric halves plus the rest of the wall (3 faces total).
            assert_eq!(
                regions.len(),
                3,
                "facing +x across seam: two slot halves + wall"
            );
            assert!(
                (areas[0] - want_inside / 2.0).abs() < area_bound
                    && (areas[1] - want_inside / 2.0).abs() < area_bound,
                "facing +x: slot halves {:?} vs half closed form {}",
                &areas[..2],
                want_inside / 2.0
            );
            areas[0] + areas[1]
        } else {
            assert_eq!(regions.len(), 2, "facing {n:?}: two regions");
            areas[0]
        };
        assert!(
            (inside_area - want_inside).abs() < area_bound,
            "facing {n:?}: inside area {inside_area} vs closed form {want_inside}",
        );
    }
}

/// The point of a dropped NURBS at `t` (de Boor on its homogeneous points).
fn at(c: &Curve, t: f64) -> [f64; 3] {
    let Curve::Nurbs {
        degree,
        points,
        knots,
    } = c
    else {
        panic!("not a NURBS: {c:?}")
    };
    let p = *degree;
    let span = (p..points.len())
        .rev()
        .find(|&i| knots[i] <= t && knots[i] < knots[i + 1])
        .unwrap();
    let mut d: Vec<[f64; 4]> = points[span - p..=span].to_vec();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + span - p;
            let s = (t - knots[i]) / (knots[i + 1 + p - r] - knots[i]);
            d[j] = std::array::from_fn(|x| (1.0 - s) * d[j - 1][x] + s * d[j][x]);
        }
    }
    [d[p][0] / d[p][3], d[p][1] / d[p][3], d[p][2] / d[p][3]]
}

/// How far `a` is from `b`.
#[allow(clippy::disallowed_methods)] // the tests' own measure, not ops geometry
fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    let square = |x: usize| (a[x] - b[x]) * (a[x] - b[x]);
    (square(0) + square(1) + square(2)).sqrt()
}

/// The length of the curves on their intervals, by chords; each point is asserted to be on the
/// upright wall of radius `r` round the z axis, within the ten tolerances (of 5e-5) the drop takes a
/// point as on a curve for, and is given to `look`.
fn length_on_wall(made: &[(Curve, [f64; 2])], r: f64, mut look: impl FnMut([f64; 3])) -> f64 {
    let mut sum = 0.0;
    for (c, [a, b]) in made {
        let mut last: Option<[f64; 3]> = None;
        for i in 0..=2000 {
            let q = at(c, a + (b - a) * f64::from(i) / 2000.0);
            assert!(
                (apart([q[0], q[1], 0.0], [0.0; 3]) - r).abs() < 5e-4,
                "off the wall: {q:?}"
            );
            if let Some(l) = last {
                sum += apart(q, l);
            }
            last = Some(q);
            look(q);
        }
    }
    sum
}

/// tangency-labs/solidcraft#35035: a line through a cylinder's axis has its feet on both sides of
/// the wall, two upright lines of 15 mm together: from (10, 0, 35) down to the height it crosses
/// the axis at, `35 - 15 * 20/35`, and from there down to (-10, 0, 20) on the other side. They were
/// joined by a curve straight through the cylinder. The same where a place looked at along the line
/// is on the axis itself (halfway, from x = 20 to -20), and at an angle.
#[test]
fn a_line_through_a_cylinders_axis_drops_onto_both_sides_of_its_wall() {
    let can = make_cylinder([0.0; 3], 10.0, 50.0).unwrap();
    let (_, order) = can.to_record().unwrap();
    let wall = face(&can, &order, None);
    let (c, s) = (0.8, 0.6);
    for (from, to, x) in [
        (20.0, -15.0, [1.0, 0.0]),
        (20.0, -20.0, [1.0, 0.0]),
        (20.0, -15.0, [c, s]),
        (7.0, -20.0, [c, s]),
    ] {
        let line = Curve::Line {
            start: [from * x[0], from * x[1], 35.0],
            end: [to * x[0], to * x[1], 20.0],
        };
        let DroppedPath::Whole(made) = drop_path(&can, &order, wall, &[line], 5e-5).unwrap() else {
            panic!("{from} to {to} along {x:?} is refused")
        };
        let turn = 35.0 - 15.0 * from / (from - to);
        let length = length_on_wall(&made, 10.0, |q| {
            let side = q[0] * x[0] + q[1] * x[1];
            let want = if q[2] > turn { 10.0 } else { -10.0 };
            assert!(
                (side - want).abs() < 1e-3 || (q[2] - turn).abs() < 1e-3,
                "{from} to {to} along {x:?}: {q:?} is on the wrong side"
            );
        });
        // (each part stops 5e-4 short of the axis)
        assert!((length - 15.0).abs() < 2e-3, "{from} to {to}: {length}");
    }
}

/// The same line a little beside the axis: its feet run half round the wall, all but at one
/// height. At `e` beside, a point `x` along the line has its foot at the angle `atan2(e, x)`, so
/// between x = 20 and -15 it turns by `pi - e/20 - e/15`, and the curve is no shorter than either
/// that arc or the 15 mm it goes down, and no longer than both.
#[test]
fn a_line_just_beside_a_cylinders_axis_drops_round_its_wall() {
    let can = make_cylinder([0.0; 3], 10.0, 50.0).unwrap();
    let (_, order) = can.to_record().unwrap();
    let wall = face(&can, &order, None);
    let mut built = 0;
    for e in [0.001, 0.01, 0.1, 1.0] {
        let line = Curve::Line {
            start: [20.0, e, 35.0],
            end: [-15.0, e, 20.0],
        };
        let DroppedPath::Whole(made) = drop_path(&can, &order, wall, &[line], 5e-5).unwrap() else {
            continue;
        };
        built += 1;
        let arc = 10.0 * (std::f64::consts::PI - e / 20.0 - e / 15.0);
        let length = length_on_wall(&made, 10.0, |q| {
            assert!(q[1] > -1e-3, "round the far side at {e}: {q:?}");
        });
        assert!(
            length > arc - 1e-2 && length < arc + 15.0 + 1e-2,
            "{e} beside the axis: {length} against {arc}"
        );
    }
    assert!(built >= 2, "only {built} of 4 built");
}

/// A line square to the wall, right through the axis (or the middle of a torus's tube), has a point on each side for feet: there is
/// no curve to give, and it is refused rather than drawn across.
#[test]
fn a_line_square_to_a_round_wall_through_its_axis_is_refused() {
    let can = make_cylinder([0.0; 3], 10.0, 50.0).unwrap();
    let (_, order) = can.to_record().unwrap();
    let wall = face(&can, &order, None);
    for y in [0.0, 6.0] {
        let line = Curve::Line {
            start: [15.0, y, 25.0],
            end: [-9.0, -0.6 * y, 25.0],
        };
        let made = drop_path(&can, &order, wall, &[line], 5e-5);
        assert!(!matches!(made, Ok(DroppedPath::Whole(_))), "{y}: {made:?}");
    }
    let ring = make_torus([0.0; 3], 30.0, 10.0).unwrap();
    let (_, order) = ring.to_record().unwrap();
    let wall = face(&ring, &order, None);
    let line = Curve::Line {
        start: [37.8, 0.0, 10.4],
        end: [25.8, 0.0, -5.6],
    };
    let made = drop_path(&ring, &order, wall, &[line], 5e-5);
    assert!(!matches!(made, Ok(DroppedPath::Whole(_))), "{made:?}");
}

/// The point of the torus round the z axis nearest `p`: `minor` from the nearest point of the
/// circle its tube runs along.
fn foot_on_torus(p: [f64; 3], major: f64, minor: f64) -> [f64; 3] {
    let out = major / apart([p[0], p[1], 0.0], [0.0; 3]);
    let c = [p[0] * out, p[1] * out, 0.0];
    let far = apart(p, c);
    std::array::from_fn(|x| c[x] + (p[x] - c[x]) * minor / far)
}

/// A line that crosses the middle of a torus's tube at a slant has its feet on both sides of the
/// tube, and the curves are as long as the way of the feet (measured here point by point) on the
/// one side and on the other. Right beside the crossing the drop's curves ran on round the tube by
/// up to 2 mm and back, each point of them within the tolerance of the line's normals.
#[test]
fn a_line_through_the_middle_of_a_toruss_tube_drops_no_further_than_its_feet() {
    for (major, minor) in [(30.0, 10.0), (56.5, 25.0)] {
        let ring = make_torus([0.0; 3], major, minor).unwrap();
        let (_, order) = ring.to_record().unwrap();
        let wall = face(&ring, &order, None);
        for d in [[0.48, 0.6, 0.64], [0.8, 0.6, 0.0], [0.48, -0.64, 0.6]] {
            let on = |s: f64| [major + s * d[0], s * d[1], s * d[2]];
            let (start, end) = (1.3 * minor, -0.7 * minor);
            let line = Curve::Line {
                start: on(start),
                end: on(end),
            };
            let DroppedPath::Whole(made) = drop_path(&ring, &order, wall, &[line], 5e-5).unwrap()
            else {
                panic!("{major} {d:?} is refused")
            };
            let mut want = 0.0;
            for side in [start, end] {
                for i in 1..=4000 {
                    let foot = |i: i32| {
                        foot_on_torus(on(side * f64::from(i).max(1e-3) / 4000.0), major, minor)
                    };
                    want += apart(foot(i), foot(i - 1));
                }
            }
            let mut length = 0.0;
            for (c, [a, b]) in &made {
                let place = |i: i32| at(c, a + (b - a) * f64::from(i) / 4000.0);
                for i in 1..=4000 {
                    let q = place(i);
                    let off = apart(q, foot_on_torus(q, major, minor));
                    assert!(off < 5e-4, "off the tube: {q:?}");
                    length += apart(q, place(i - 1));
                }
            }
            assert!(
                (length - want).abs() < 2e-2,
                "{major} {d:?}: {length} against {want}"
            );
        }
    }
}

/// The way of the feet of the line from `start` to `end`, by chords ever shorter where they move
/// fast; a jump of them, over less than 1e-12 of the line, is left out. (Right beside an axis they
/// run a good way round the wall over 1e-8 of it.)
fn way_of_feet(foot: impl Fn([f64; 3]) -> [f64; 3], start: [f64; 3], end: [f64; 3]) -> f64 {
    let on = |t: f64| foot(std::array::from_fn(|x| start[x] + t * (end[x] - start[x])));
    let mut way = 0.0;
    let mut runs: Vec<(f64, f64)> = (0..400)
        .map(|i| (f64::from(i) / 400.0, f64::from(i + 1) / 400.0))
        .collect();
    while let Some((a, b)) = runs.pop() {
        let far = apart(on(a), on(b));
        if far < 0.02 {
            way += far;
        } else if b - a > 1e-12 {
            let m = 0.5 * (a + b);
            runs.extend([(a, m), (m, b)]);
        }
    }
    way
}

/// The length of the curves `line` drops to on the wall of `body`, each point on it within ten
/// tolerances and the feet of places along the line, its ends among them, on the curves; `None`
/// where it is refused.
fn dropped_length(
    body: &Body,
    line: [[f64; 3]; 2],
    foot: impl Fn([f64; 3]) -> [f64; 3],
    tolerance: f64,
) -> Option<f64> {
    let (_, order) = body.to_record().unwrap();
    let wall = face(body, &order, None);
    let given = Curve::Line {
        start: line[0],
        end: line[1],
    };
    let DroppedPath::Whole(made) = drop_path(body, &order, wall, &[given], tolerance).unwrap()
    else {
        return None;
    };
    let mut length = 0.0;
    let feet: [[f64; 3]; 33] = std::array::from_fn(|i| {
        let t = i as f64 / 32.0;
        foot(std::array::from_fn(|x| {
            line[0][x] + t * (line[1][x] - line[0][x])
        }))
    });
    let mut off = [f64::INFINITY; 33];
    for (c, [a, b]) in &made {
        let place = |i: i32| at(c, a + (b - a) * f64::from(i) / 20000.0);
        for i in 0..=20000 {
            let q = place(i);
            for (off, foot) in off.iter_mut().zip(feet) {
                *off = off.min(apart(q, foot));
            }
            if i == 0 {
                continue;
            }
            assert!(apart(q, foot(q)) < 10.0 * tolerance, "off the wall: {q:?}");
            length += apart(q, place(i - 1));
        }
    }
    // (the places looked at are a 20000th of a curve apart)
    let near = 10.0 * tolerance + length / 20000.0;
    for (off, foot) in off.iter().zip(feet) {
        // (a place on the axis itself has no one foot)
        let one = foot.iter().all(|x| x.is_finite());
        assert!(!one || *off < near, "{off} from the foot {foot:?}");
    }
    Some(length)
}

/// Three lines that pass an axis by 7e-5 to 4e-4 mm. Their curves held every foot and lay on the
/// wall, and still ran on round it and back by 1 to 3 mm. Each is as long as the way of its feet,
/// or refused.
#[test]
fn a_line_that_all_but_meets_an_axis_drops_no_further_than_its_feet() {
    let can = make_cylinder(
        [-210.7935728505949, 43.293611135174785, 0.0],
        65.64986347024869,
        295.0,
    )
    .unwrap();
    let on_can = |p: [f64; 3]| {
        let (x, y) = (p[0] + 210.7935728505949, p[1] - 43.293611135174785);
        let out = 65.64986347024869 / apart([x, y, 0.0], [0.0; 3]);
        [
            x * out - 210.7935728505949,
            y * out + 43.293611135174785,
            p[2],
        ]
    };
    let line = [
        [-142.63193097055878, 0.17715075111225714, 159.27882386151722],
        [-243.9263357542174, 64.251401364414, 141.80081646380424],
    ];
    let way = way_of_feet(on_can, line[0], line[1]);
    if let Some(length) = dropped_length(&can, line, on_can, 7e-5) {
        assert!(
            (length - way).abs() < 0.05,
            "the wall: {length} against {way}"
        );
    }
    for (center, major, minor, line) in [
        (
            [-279.14409925438366, 129.5440850969319, 225.91431727838346],
            91.5443010874138,
            26.493730399738446,
            [
                [-370.17999312816437, 116.64116352117223, 196.39740589281695],
                [-369.22871932237666, 114.88780824046246, 246.72629656290334],
            ],
        ),
        (
            [-11.014118117203736, 0.0, 0.0],
            19.90065782791553,
            5.778772248510476,
            [
                [-36.344021668856186, 3.142313905209546, 3.8048241426127714],
                [-29.076060490418612, 3.1226377782660233, -1.0663684322064226],
            ],
        ),
    ] {
        let ring = make_torus(center, major, minor).unwrap();
        let on_ring = |p: [f64; 3]| {
            let q = foot_on_torus(std::array::from_fn(|x| p[x] - center[x]), major, minor);
            std::array::from_fn(|x| q[x] + center[x])
        };
        let way = way_of_feet(on_ring, line[0], line[1]);
        if let Some(length) = dropped_length(&ring, line, on_ring, 1e-6 * major) {
            assert!(
                (length - way).abs() < 0.05,
                "{major}: {length} against {way}"
            );
        }
    }
}

/// Lines that pass an axis by 0.005 to 0.1 mm, where the feet run fastest. Their curves were 0.2 to
/// 2.4 mm too long. Those that `builds` says have to be built; the others may be refused. (They come
/// from cylinders whose seam is 0.613 radians round from the x axis, so they are turned back by it.)
#[test]
#[allow(clippy::disallowed_methods)] // the test's own lines, not ops computing geometry
fn a_line_beside_an_axis_drops_no_further_than_its_feet_at_any_size() {
    let (sin, cos) = det::sin_cos(0.613);
    for (r, height, builds, line) in [
        (
            20.0,
            100.0,
            true,
            [
                [-49.71559401414461, 16.83178622297311, 47.54160550621766],
                [65.1701720719822, -22.050841173646933, 47.54160550621766],
            ],
        ),
        (
            37.5,
            187.5,
            false,
            [
                [88.56767934948927, -6.35054841031889, 81.10123689737343],
                [-501.2126315701215, 36.00509911381672, 81.10123689737343],
            ],
        ),
        (
            60.0,
            300.0,
            false,
            [
                [164.0729578329693, 75.05160318244882, 146.28113183051408],
                [-221.7285233944199, -101.3990300105892, 146.28113183051408],
            ],
        ),
        (
            60.0,
            300.0,
            true,
            [
                [29.264090322780465, -37.76029603189816, 157.0142222733079],
                [-33.97219422887158, 44.18901088618297, 157.0142222733079],
            ],
        ),
    ] {
        let can = make_cylinder([0.0; 3], r, height).unwrap();
        let on_can = |p: [f64; 3]| {
            let out = r / apart([p[0], p[1], 0.0], [0.0; 3]);
            [p[0] * out, p[1] * out, p[2]]
        };
        let line = line.map(|p: [f64; 3]| [p[0] * cos + p[1] * sin, p[1] * cos - p[0] * sin, p[2]]);
        // a millionth of the body's size
        let tolerance = 1e-6 * apart([2.0 * r, 2.0 * r, height], [0.0; 3]);
        let way = way_of_feet(on_can, line[0], line[1]);
        match dropped_length(&can, line, on_can, tolerance) {
            Some(length) => assert!((length - way).abs() < 0.05, "{r}: {length} against {way}"),
            None => assert!(!builds, "{r}: {line:?} is refused"),
        }
    }
}

/// A line 0.001 mm beside the middle of a torus's tube: a drop within the tolerance is 4e-4 mm off
/// the tube right at the seam, where the curve is cut, so it has to be dropped finer.
#[test]
fn a_line_beside_the_middle_of_a_tube_drops_onto_it_at_the_seam_too() {
    let ring = make_torus([0.0; 3], 10.0, 3.0).unwrap();
    let on_ring = |p: [f64; 3]| foot_on_torus(p, 10.0, 3.0);
    let line = [
        [12.675558813782192, 0.5208161199651764, -2.4663560653083785],
        [7.80614203971768, -0.4268782351379933, 2.024734366942383],
    ];
    let way = way_of_feet(on_ring, line[0], line[1]);
    let length = dropped_length(&ring, line, on_ring, 3.7e-5).expect("the torus's is refused");
    assert!(
        (length - way).abs() < 0.02,
        "the torus: {length} against {way}"
    );
}

/// A line many times longer than the wall is round: its feet go half round it between two of the
/// places looked at along the line, which move further than they do. Through the axis they are 15 mm
/// of upright line on two sides; beside it each curve is as long as the way of its feet, or refused.
#[test]
fn a_long_line_past_a_thin_cylinder_drops_no_further_than_its_feet() {
    for r in [10.0, 1.0] {
        let rod = make_cylinder([0.0; 3], r, 50.0).unwrap();
        let on_rod = |p: [f64; 3]| {
            let out = r / apart([p[0], p[1], 0.0], [0.0; 3]);
            [p[0] * out, p[1] * out, p[2]]
        };
        let mut through = false;
        for e in [0.0, 0.001, 0.01, 0.1, 1.0] {
            let line = [[100.0, e, 35.0], [-100.0, e, 20.0]];
            let way = if e == 0.0 {
                15.0
            } else {
                way_of_feet(on_rod, line[0], line[1])
            };
            if let Some(length) = dropped_length(&rod, line, on_rod, 5e-5) {
                assert!(
                    (length - way).abs() < 0.02,
                    "{r} {e}: {length} against {way}"
                );
                through |= e == 0.0;
            }
        }
        assert!(through, "{r}: through the axis is refused");
    }
}

/// The foot of a point on a wall.
type FootOf<'a> = &'a dyn Fn([f64; 3]) -> [f64; 3];

/// The foot of `p` on the wall of a cone up the z axis, its radius `low` at z = 0 and `top` at
/// `height`: in the plane through `p` and the axis, square to the wall's line there.
fn foot_on_cone(p: [f64; 3], low: f64, top: f64, height: f64) -> [f64; 3] {
    let out = apart([p[0], p[1], 0.0], [0.0; 3]);
    let (dr, dz) = (top - low, height);
    let s = ((out - low) * dr + p[2] * dz) / (dr * dr + dz * dz);
    let rho = low + s * dr;
    [p[0] * rho / out, p[1] * rho / out, s * dz]
}

/// tangency-labs/solidcraft#40797: lines that pass close beside the axis of a round body, or the
/// middle of a ball or a tube, by a hundred thousandth of a millimetre to a few hundredths, level
/// and rising. Their feet run half round the wall while the line hardly moves. Each was refused
/// over some or all of these distances; each is built, as long as the way of its feet.
#[test]
fn a_line_close_beside_an_axis_drops_to_its_whole_way_round_the_wall() {
    let r = 18.0;
    let can = make_cylinder([0.0; 3], r, 60.0).unwrap();
    let on_can = |p: [f64; 3]| {
        let out = r / apart([p[0], p[1], 0.0], [0.0; 3]);
        [p[0] * out, p[1] * out, p[2]]
    };
    let cone = make_cone([0.0; 3], 24.0, 12.0, 60.0).unwrap();
    let on_cone = |p: [f64; 3]| foot_on_cone(p, 24.0, 12.0, 60.0);
    let ball = make_sphere([0.0, 0.0, 30.0], r).unwrap();
    let on_ball = |p: [f64; 3]| {
        let c = [0.0, 0.0, 30.0];
        let out = r / apart(p, c);
        std::array::from_fn(|x| c[x] + (p[x] - c[x]) * out)
    };
    let ring = make_torus([0.0, 0.0, 30.0], 40.0, r).unwrap();
    let on_ring = |p: [f64; 3]| {
        let q = foot_on_torus([p[0], p[1], p[2] - 30.0], 40.0, r);
        [q[0], q[1], q[2] + 30.0]
    };
    let mut wrong = Vec::new();
    for e in [1e-5, 1e-3, 8e-3, 0.05] {
        for rise in [0.0, 3.0] {
            let by = |x: f64| {
                [
                    [x - 16.0, e, 30.0 - 16.0 * rise / 16.0],
                    [x + 11.0, e, 30.0 + 11.0 * rise / 16.0],
                ]
            };
            // (beside the ring's tube the line runs out from the axis, `e` to its side)
            let feet: [(&str, &Body, FootOf, f64); 4] = [
                ("cylinder", &can, &on_can, 0.0),
                ("cone", &cone, &on_cone, 0.0),
                ("ball", &ball, &on_ball, 0.0),
                ("ring", &ring, &on_ring, 40.0),
            ];
            for (name, body, foot, x) in feet {
                let mut line = by(x);
                if name == "ring" {
                    for p in &mut line {
                        (p[1], p[2]) = (p[2] - 30.0, 30.0 + e);
                    }
                }
                let way = way_of_feet(foot, line[0], line[1]);
                match dropped_length(body, line, foot, 5e-5) {
                    Some(length) if (length - way).abs() < 1e-2 => {}
                    other => wrong.push(format!("{name} {e} rise {rise}: {other:?}, not {way}")),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
