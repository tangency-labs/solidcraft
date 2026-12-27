use super::super::{Curve, CurveEval, SurfaceEval};
use super::*;

/// The control heights of a cubic along u, in x and y.
const CUBIC: [[f64; 2]; 4] = [[0.0, 0.0], [8.0, 16.0], [16.0, -8.0], [24.0, 8.0]];

/// The cubic [`CUBIC`] extruded 20 mm along z: knots 0 0 0 0 1 1 1 1 by 0 0 20 20.
fn wall() -> Surface {
    Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 20.0, 20.0],
        points: CUBIC
            .iter()
            .map(|&[x, y]| vec![[x, y, 0.0], [x, y, 20.0]])
            .collect(),
    }
}

/// A quarter of a cylinder of radius 1 about z, 10 mm high, u the arc.
fn quarter() -> Surface {
    let s = 0.5_f64.sqrt();
    let arc = [[1.0, 0.0, 1.0], [s, s, s], [0.0, 1.0, 1.0]];
    Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 10.0, 10.0],
        homogeneous: arc
            .iter()
            .map(|&[x, y, w]| vec![[x, y, 0.0, w], [x, y, 10.0 * w, w]])
            .collect(),
    }
}

/// The straight pcurve through `points`, evenly spaced.
fn line(points: &[[f64; 2]]) -> Curve2 {
    let last = points.len() - 1;
    let mut knots = vec![0.0];
    knots.extend((0..points.len()).map(|i| i as f64 / last as f64));
    knots.push(1.0);
    Curve2::Spline {
        knots,
        points: points.to_vec(),
    }
}

/// The loop of the straight pcurves between `corners`, closed, every other one stored backward.
fn outline(corners: &[[f64; 2]]) -> Vec<(Curve2, bool)> {
    corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .enumerate()
        .map(|(i, (&a, &b))| {
            if i % 2 == 0 {
                (line(&[a, b]), true)
            } else {
                (line(&[b, a]), false)
            }
        })
        .collect()
}

fn uses(of: &[(Curve2, bool)]) -> Vec<LoopUse<'_>> {
    of.iter()
        .map(|(pcurve, forward)| LoopUse {
            pcurve,
            forward: *forward,
            tolerance: 2e-5,
        })
        .collect()
}

fn owned(surface: &Surface, of: &[(Curve2, bool)]) -> Option<OwnSurface> {
    own_surface(surface, &uses(of)).unwrap()
}

fn box_loop([[u0, u1], [v0, v1]]: [[f64; 2]; 2]) -> Vec<(Curve2, bool)> {
    outline(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]])
}

/// The largest distance between two surfaces at the same parameters, on a 13 × 13 grid of `on`.
fn apart(a: &Surface, b: &Surface, on: [[f64; 2]; 2]) -> f64 {
    let (a, b) = (SurfaceEval::new(a).unwrap(), SurfaceEval::new(b).unwrap());
    let [[u0, u1], [v0, v1]] = on;
    let mut most = 0.0_f64;
    for i in 0..=12 {
        for j in 0..=12 {
            let uv = [
                u0 + (u1 - u0) * f64::from(i) / 12.0,
                v0 + (v1 - v0) * f64::from(j) / 12.0,
            ];
            most = most.max(a.point(uv).unwrap().dist(b.point(uv).unwrap()));
        }
    }
    most
}

fn near(a: [f64; 3], b: [f64; 3]) {
    for (a, b) in a.into_iter().zip(b) {
        assert!((a - b).abs() < 1e-12, "{a} is not {b}");
    }
}

/// Cut across its rulings at v = 15 of [0, 20]: linear in v, so the new row is a quarter of the
/// first and three quarters of the last, the rail at z = 15; the knots keep their values.
#[test]
fn a_wall_cut_across_its_rulings_gets_the_lower_net() {
    let on = [[0.0, 1.0], [0.0, 15.0]];
    let made = owned(&wall(), &box_loop(on)).unwrap();
    assert_eq!(made.domain, on);
    assert_eq!(made.moved, 0.0);
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = &made.surface
    else {
        panic!("a polynomial surface stays one");
    };
    assert_eq!(u_knots, &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    assert_eq!(v_knots, &[0.0, 0.0, 15.0, 15.0]);
    for (row, [x, y]) in points.iter().zip(CUBIC) {
        assert_eq!(row.len(), 2);
        near(row[0], [x, y, 0.0]);
        near(row[1], [x, y, 15.0]);
    }
    assert!(apart(&wall(), &made.surface, on) < 1e-12);
}

/// The half u in [0, 1/2] of the cubic by de Casteljau: P0, (P0 + P1) / 2,
/// (P0 + 2 P1 + P2) / 4, (P0 + 3 P1 + 3 P2 + P3) / 8 = (0, 0), (4, 8), (8, 6), (12, 4).
#[test]
fn a_wall_cut_along_a_ruling_gets_de_casteljaus_half() {
    let on = [[0.0, 0.5], [0.0, 20.0]];
    let made = owned(&wall(), &box_loop(on)).unwrap();
    let Surface::Spline {
        u_knots, points, ..
    } = &made.surface
    else {
        panic!("a polynomial surface stays one");
    };
    assert_eq!(u_knots, &[0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 0.5]);
    for (row, [x, y]) in points
        .iter()
        .zip([[0.0, 0.0], [4.0, 8.0], [8.0, 6.0], [12.0, 4.0]])
    {
        near(row[0], [x, y, 0.0]);
        near(row[1], [x, y, 20.0]);
    }
    assert!(apart(&wall(), &made.surface, on) < 1e-12);
}

/// Cut on all four sides, the loop run the other way round, and from any start.
#[test]
fn a_box_inside_the_surface_is_found_either_way_round() {
    let on = [[0.25, 0.75], [5.0, 15.0]];
    let mut corners = vec![[0.25, 5.0], [0.75, 5.0], [0.75, 15.0], [0.25, 15.0]];
    for _ in 0..2 {
        for _ in 0..4 {
            corners.rotate_left(1);
            let made = owned(&wall(), &outline(&corners)).unwrap();
            assert_eq!(made.domain, on);
            assert!(apart(&wall(), &made.surface, on) < 1e-12);
        }
        corners.reverse();
    }
}

/// A side in several edges, and pcurves with many points on it.
#[test]
fn a_side_may_be_several_edges() {
    let on = [[0.0, 1.0], [0.0, 15.0]];
    let of = vec![
        (line(&[[0.0, 0.0], [0.3, 0.0], [0.4, 0.0]]), true),
        (line(&[[0.4, 0.0], [1.0, 0.0]]), true),
        (line(&[[1.0, 0.0], [1.0, 15.0]]), true),
        (
            line(&[[0.0, 15.0], [0.2, 15.0], [0.9, 15.0], [1.0, 15.0]]),
            false,
        ),
        (line(&[[0.0, 15.0], [0.0, 0.0]]), true),
    ];
    let made = owned(&wall(), &of).unwrap();
    assert_eq!(made.domain, on);
    assert_eq!(made.pcurves.len(), 5);
}

/// A quarter circle's homogeneous controls (1, 0, 1), (s, s, s), (0, 1, 1) with s = √½, cut at
/// 1/2: the last control is (1 + 2s, 1 + 2s, 2 + 2s) / 4, the point at 45 degrees.
#[test]
fn a_rational_surface_is_cut_with_its_weights() {
    let on = [[0.0, 0.5], [0.0, 10.0]];
    let made = owned(&quarter(), &box_loop(on)).unwrap();
    let Surface::RationalSpline { homogeneous, .. } = &made.surface else {
        panic!("a rational surface stays one");
    };
    let s = 0.5_f64.sqrt();
    let [x, y, _, w] = homogeneous[2][0];
    near(
        [x, y, w],
        [
            (1.0 + 2.0 * s) / 4.0,
            (1.0 + 2.0 * s) / 4.0,
            (2.0 + 2.0 * s) / 4.0,
        ],
    );
    near([x / w, y / w, 0.0], [s, s, 0.0]);
    assert!(apart(&quarter(), &made.surface, on) < 1e-12);
}

/// A closed uniform cubic (knots −3 … 9 on six controls and three repeated), its period [0, 6]:
/// the piece [1.5, 4] is clamped, the same points at the same parameters.
#[test]
fn a_periodic_surface_is_clamped_where_it_is_cut() {
    let ring = [
        [10.0, 0.0],
        [5.0, 9.0],
        [-5.0, 9.0],
        [-10.0, 0.0],
        [-5.0, -9.0],
        [5.0, -9.0],
    ];
    let ring = Surface::Spline {
        u_knots: (-3..=9).map(f64::from).collect(),
        v_knots: vec![0.0, 0.0, 8.0, 8.0],
        points: ring
            .iter()
            .cycle()
            .take(9)
            .map(|&[x, y]| vec![[x, y, 0.0], [x, y, 8.0]])
            .collect(),
    };
    let on = [[1.5, 4.0], [0.0, 8.0]];
    let made = owned(&ring, &box_loop(on)).unwrap();
    let Surface::Spline {
        u_knots, points, ..
    } = &made.surface
    else {
        panic!("a polynomial surface stays one");
    };
    assert_eq!(u_knots, &[1.5, 1.5, 1.5, 1.5, 2.0, 3.0, 4.0, 4.0, 4.0, 4.0]);
    assert_eq!(points.len(), 6);
    assert!(apart(&ring, &made.surface, on) < 1e-12);
    // cut across only: the closed direction keeps its knots, and the seam its two uses
    let on = [[0.0, 6.0], [0.0, 3.0]];
    let made = owned(&ring, &box_loop(on)).unwrap();
    let Surface::Spline { u_knots, .. } = &made.surface else {
        panic!("a polynomial surface stays one");
    };
    assert_eq!(u_knots.first(), Some(&-3.0));
    assert!(apart(&ring, &made.surface, on) < 1e-12);
}

/// A pcurve that strays by rounding is put on its side, on the knot when that is where it is; one
/// that strays by more than the surface can move by keeps the face a trim.
#[test]
fn a_side_within_rounding_is_taken_and_a_near_one_is_not() {
    let strayed = |by: f64| {
        let mut of = box_loop([[0.0, 1.0], [0.0, 15.0]]);
        of[2] = (line(&[[1.0, 15.0], [0.5, 15.0 + by], [0.0, 15.0]]), true);
        of
    };
    let made = owned(&wall(), &strayed(1e-12)).unwrap();
    assert!(made.moved > 0.0 && made.moved < 1e-11);
    let Curve2::Spline { points, .. } = &made.pcurves[2] else {
        panic!("a spline pcurve stays one");
    };
    assert!(points.iter().all(|p| p[1] == made.domain[1][1]));
    // past the band of 1e-7 × 21, and a slanted and a bent one far past it
    assert_eq!(owned(&wall(), &strayed(1e-5)), None);
    assert_eq!(owned(&wall(), &strayed(0.5)), None);
    let slanted = outline(&[[0.0, 0.0], [1.0, 0.0], [1.0, 15.0], [0.0, 14.999]]);
    assert_eq!(owned(&wall(), &slanted), None);
    // inside the band, but the surface moves 1e-4 mm per unit of 1e-7: 1000 mm for the range
    let long = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1000.0, 0.0]],
            vec![[10.0, 0.0, 0.0], [10.0, 1000.0, 1.0]],
        ],
    };
    let mut of = box_loop([[0.0, 1.0], [0.0, 0.5]]);
    of[2] = (line(&[[1.0, 0.5], [0.5, 0.5 + 1.5e-7], [0.0, 0.5]]), true);
    assert_eq!(owned(&long, &of), None);
}

/// A side that a cut left a rounding short of a knot is on the knot, so no span of rounding only
/// is left at the surface's end.
#[test]
fn a_side_a_rounding_off_a_knot_is_on_it() {
    let Surface::Spline { points, .. } = wall() else {
        panic!("a spline");
    };
    let two = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 3.0, 4.0, 4.0],
        v_knots: vec![0.0, 0.0, 20.0, 20.0],
        points,
    };
    let short = 3.0 - 4.440_892_098_500_626e-16;
    let made = owned(&two, &box_loop([[0.0, short], [0.0, 20.0]])).unwrap();
    assert_eq!(made.domain, [[0.0, 3.0], [0.0, 20.0]]);
    let Surface::Spline { u_knots, .. } = &made.surface else {
        panic!("a polynomial surface stays one");
    };
    assert_eq!(u_knots, &[0.0, 0.0, 1.0, 3.0, 3.0]);
}

/// A flat surface `reach` mm long for u in [0, 1], with a knot at 1/2, up to u = 1/2 + 5e-9: on one
/// 100 mm long that is 5e-7 mm past the knot, which the edges allow (1e-5 mm), and the side is on
/// the knot. On one 10 m long it is 5e-5 mm past it, which they do not: the side stays where it is,
/// and the net's last row with it, at x = 5000.00005.
#[test]
fn a_side_farther_off_a_knot_than_its_edge_allows_stays_where_it_is() {
    let past = 0.500_000_005_f64;
    let ends = |reach: f64| {
        let flat = Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: [0.0, 0.5, 1.0]
                .iter()
                .map(|&u| vec![[u * reach, 0.0, 0.0], [u * reach, 1.0, 0.0]])
                .collect(),
        };
        let made = owned(&flat, &box_loop([[0.0, past], [0.0, 1.0]])).unwrap();
        let Surface::Spline { points, .. } = &made.surface else {
            panic!("a polynomial surface stays one");
        };
        (made.domain[0], made.moved, points[points.len() - 1][0][0])
    };
    let (domain, moved, last) = ends(100.0);
    assert_eq!((domain, last), ([0.0, 0.5], 50.0));
    assert!((moved - 5e-7).abs() < 1e-12, "{moved}");
    let (domain, moved, last) = ends(10_000.0);
    assert_eq!((domain, moved), ([0.0, past], 0.0));
    assert!((last - 5_000.000_05).abs() < 1e-9, "{last}");
}

/// S(u, v) = (100 u, v, 0) with a knot at u = 1/2, up to u = 1/2 + 5e-9. On the knot, that side and
/// the ends of the two beside it move by 5e-7 mm. The side's own edge, of tolerance 2e-5 mm, allows
/// 1e-5. Edges beside it of 2e-5 mm do too; one of 1e-7 mm allows 5e-8, and the side stays where it
/// is and nothing moves.
#[test]
fn a_side_goes_onto_a_knot_only_as_far_as_the_edges_beside_it_allow() {
    let past = 0.500_000_005_f64;
    let flat = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [0.0, 50.0, 100.0]
            .iter()
            .map(|&x| vec![[x, 0.0, 0.0], [x, 1.0, 0.0]])
            .collect(),
    };
    // the loop: along v = 0, up the side near the knot, back along v = 1, down u = 0
    let of = box_loop([[0.0, past], [0.0, 1.0]]);
    for (low, top, end) in [
        (2e-5, 2e-5, 0.5),
        (1e-7, 1e-7, past),
        (1e-7, 2e-5, past),
        (2e-5, 1e-7, past),
    ] {
        let mut edges = uses(&of);
        edges[0].tolerance = low;
        edges[2].tolerance = top;
        let made = own_surface(&flat, &edges).unwrap().unwrap();
        assert_eq!(made.domain, [[0.0, end], [0.0, 1.0]], "{low} {top}");
        let want = if end == past { 0.0 } else { 5e-7 };
        assert!((made.moved - want).abs() < 1e-12, "{}", made.moved);
    }
}

/// An outline with a step holds a third value; one that leaves the surface's range (a face over
/// a closed surface's start) is no box of it.
#[test]
fn a_step_and_a_box_past_the_range_stay_trims() {
    let step = outline(&[
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 10.0],
        [0.5, 10.0],
        [0.5, 15.0],
        [0.0, 15.0],
    ]);
    assert_eq!(owned(&wall(), &step), None);
    assert_eq!(owned(&wall(), &box_loop([[0.5, 1.5], [0.0, 20.0]])), None);
}

/// A cone-like patch, its row at v = 20 one point: the loop's two sides meet there, a side apart
/// in the parameters. The same gap on a row that is not one point is no box.
#[test]
fn a_pole_closes_the_loop_and_a_gap_does_not() {
    let Surface::Spline {
        u_knots,
        v_knots,
        mut points,
    } = wall()
    else {
        panic!("a spline");
    };
    for row in &mut points {
        row[1] = [12.0, 4.0, 20.0];
    }
    let cone = Surface::Spline {
        u_knots,
        v_knots,
        points,
    };
    let of = |v: f64| {
        vec![
            (line(&[[0.0, v], [1.0, v]]), true),
            (line(&[[1.0, v], [1.0, 20.0]]), true),
            (line(&[[0.0, 20.0], [0.0, v]]), true),
        ]
    };
    let on = [[0.0, 1.0], [5.0, 20.0]];
    let made = owned(&cone, &of(5.0)).unwrap();
    assert_eq!(made.domain, on);
    assert_eq!(made.pcurves.len(), 3);
    assert!(apart(&cone, &made.surface, on) < 1e-12);
    assert_eq!(owned(&wall(), &of(5.0)), None);
}

/// Input that does not fit is refused, and no surface but a spline has a net to cut.
#[test]
fn what_is_no_spline_or_does_not_fit() {
    let on = box_loop([[0.0, 1.0], [0.0, 15.0]]);
    let plane = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    assert_eq!(owned(&plane, &on), None);
    assert_eq!(owned(&wall(), &[]), None);
    let short = Surface::Spline {
        u_knots: vec![0.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![vec![[0.0; 3]; 2]; 4],
    };
    assert!(matches!(
        own_surface(&short, &uses(&on)),
        Err(Error::Invalid(_))
    ));
    let wild = [(line(&[[f64::NAN, 0.0], [1.0, 0.0]]), true)];
    assert_eq!(owned(&wall(), &wild), None);
}

/// The bound on what a side moved by holds the rounding of computing it. A flat patch 1 mm high over
/// v in [0, 3] moves by 1/3 mm per unit of v, which rounds down; a side that strays by 2⁻⁴⁰ is put
/// in the middle, 2⁻⁴¹ from both, so it moves by 2⁻⁴¹ / 3 exactly, and the bound is not less.
#[test]
fn the_bound_on_a_moved_side_includes_its_rounding() {
    let flat = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 3.0, 3.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        ],
    };
    let mut of = box_loop([[0.0, 1.0], [0.0, 1.5]]);
    let strayed = 1.5 + crate::math::det::powi(2.0, -40);
    of[2] = (line(&[[1.0, 1.5], [0.5, strayed], [0.0, 1.5]]), true);
    let made = owned(&flat, &of).unwrap();
    let moved = crate::math::det::powi(2.0, -41);
    assert_eq!(made.domain, [[0.0, 1.0], [0.0, 1.5 + moved]]);
    // 3 × the bound less the true 2⁻⁴¹, rounded once
    assert!(made.moved.mul_add(3.0, -moved) >= 0.0, "{}", made.moved);
    assert!(made.moved < moved / 3.0 * (1.0 + 1e-14));
}

/// The line that holds u = 1/2 of the wall is the ruling over the middle of its cubic, by de
/// Casteljau (P0 + 3 P1 + 3 P2 + P3) / 8 = (12, 4), and the one that holds v = 15 is the cubic
/// itself at z = 15, on its own knots.
#[test]
fn a_parameter_line_is_a_row_of_the_net() {
    let whole = box_loop([[0.0, 1.0], [0.0, 20.0]]);
    let line = |held, value| {
        parameter_line(&wall(), &uses(&whole), held, value)
            .unwrap()
            .unwrap()
    };
    let up = line(Held::U, 0.5);
    assert_eq!((up.degree, up.value), (1, 0.5));
    assert_eq!(up.knots, [0.0, 0.0, 20.0, 20.0]);
    assert_eq!(up.uv, [[0.5, 0.0], [0.5, 20.0]]);
    for (&[x, y, z, w], height) in up.points.iter().zip([0.0, 20.0]) {
        near([x, y, z], [12.0, 4.0, height]);
        assert_eq!(w, 1.0);
    }
    let level = line(Held::V, 15.0);
    assert_eq!(level.degree, 3);
    assert_eq!(level.uv, [[0.0, 15.0], [1.0, 15.0]]);
    assert_eq!(level.knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    assert_eq!(level.points.len(), 4);
    for (&[x, y, z, _], [cx, cy]) in level.points.iter().zip(CUBIC) {
        near([x, y, z], [cx, cy, 15.0]);
    }
}

/// A face that reaches only to v = 15 has its line over that, and no line at 15, at 17 or at 0;
/// a value that is no number, and a surface that is no spline, have none anywhere.
#[test]
fn a_parameter_line_stays_inside_its_face() {
    let part = box_loop([[0.0, 1.0], [0.0, 15.0]]);
    let line = |held, value| parameter_line(&wall(), &uses(&part), held, value);
    assert_eq!(
        line(Held::U, 0.25).unwrap().unwrap().knots,
        [0.0, 0.0, 15.0, 15.0]
    );
    for past in [0.0, 15.0, 17.0, -1.0] {
        assert_eq!(
            line(Held::V, past).unwrap(),
            Err(NoLine::Outside([0.0, 15.0]))
        );
    }
    assert!(line(Held::V, f64::NAN).is_err());
    let plane = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    assert_eq!(
        parameter_line(&plane, &uses(&part), Held::U, 0.5).unwrap(),
        Err(NoLine::NotSpline)
    );
}

/// S(u, v) = (1000 u, v, 0) with a knot at u = 1/2. A line asked for 5e-9 past the knot, 5e-6 mm, is
/// there and not on the knot, and so is one 5e-9 inside either end; the knot itself, and a value two
/// roundings off it, are the knot. The ends themselves are outside.
#[test]
fn a_parameter_line_is_where_it_was_asked_for_beside_a_knot_too() {
    let flat = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [0.0, 500.0, 1000.0]
            .iter()
            .map(|&x| vec![[x, 0.0, 0.0], [x, 1.0, 0.0]])
            .collect(),
    };
    let whole = box_loop([[0.0, 1.0], [0.0, 1.0]]);
    let line = |value: f64| parameter_line(&flat, &uses(&whole), Held::U, value).unwrap();
    for value in [0.500_000_005, 0.499_999_995, 5e-9, 1.0 - 5e-9] {
        let made = line(value).unwrap();
        assert_eq!(made.value, value);
        assert_eq!(made.uv, [[value, 0.0], [value, 1.0]]);
        for (&[x, y, z, _], end) in made.points.iter().zip([0.0, 1.0]) {
            near([x, y, z], [1000.0 * value, end, 0.0]);
        }
    }
    for value in [0.5, 0.5 + 2.0 * f64::EPSILON] {
        assert_eq!(line(value).unwrap().value, 0.5);
    }
    for value in [0.0, 1.0] {
        assert_eq!(line(value), Err(NoLine::Outside([0.0, 1.0])));
    }
}

/// The same surface, its face from u = 1/2 - 5e-9 on, just short of the knot. A line at
/// 1/2 - 3e-9 is inside the face, at x = 499.999997; the face's own end and what is before it are
/// not. A face that ends two roundings short of the knot ends on it.
#[test]
fn a_parameter_line_is_judged_by_the_face_s_own_ends_beside_a_knot() {
    let flat = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [0.0, 500.0, 1000.0]
            .iter()
            .map(|&x| vec![[x, 0.0, 0.0], [x, 1.0, 0.0]])
            .collect(),
    };
    let start = 0.499_999_995_f64;
    let part = box_loop([[start, 1.0], [0.0, 1.0]]);
    let line = |value: f64| parameter_line(&flat, &uses(&part), Held::U, value).unwrap();
    for value in [0.499_999_997, 0.5] {
        let made = line(value).unwrap();
        assert_eq!(made.value, value);
        let [x, y, z, _] = made.points[0];
        near([x, y, z], [1000.0 * value, 0.0, 0.0]);
    }
    for value in [start, 0.499_999_993] {
        assert_eq!(line(value), Err(NoLine::Outside([start, 1.0])));
    }
    let part = box_loop([[0.5 - 2.0 * f64::EPSILON, 1.0], [0.0, 1.0]]);
    assert_eq!(
        parameter_line(&flat, &uses(&part), Held::U, 0.5).unwrap(),
        Err(NoLine::Outside([0.5, 1.0]))
    );
}

/// S(u, v) = (`length` u, v, 0) with a knot at u = 1/2, its face up to u = 1/2 + 5e-9, and the line
/// v = 1/2 along u. On a surface 100 mm long the knot is 5e-7 mm short of the face's end: edges of
/// tolerance 2e-5 mm allow 1e-5 and the line ends on the knot, at x = 50; edges of 1e-7 mm allow
/// 5e-8, and it reaches the end. On one 10 m long the knot is 5e-5 mm short, more than either
/// allows, and the line reaches x = 5000.00005.
#[test]
fn a_parameter_line_reaches_its_face_s_end_beside_a_knot() {
    let past = 0.500_000_005_f64;
    let part = box_loop([[0.0, past], [0.0, 1.0]]);
    for (length, tolerance, end) in [
        (100.0, 2e-5, 0.5),
        (100.0, 1e-7, past),
        (10_000.0, 2e-5, past),
    ] {
        let flat = Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: [0.0, 0.5, 1.0]
                .iter()
                .map(|&u| vec![[u * length, 0.0, 0.0], [u * length, 1.0, 0.0]])
                .collect(),
        };
        let mut edges = uses(&part);
        for edge in &mut edges {
            edge.tolerance = tolerance;
        }
        let made = parameter_line(&flat, &edges, Held::V, 0.5)
            .unwrap()
            .unwrap();
        assert_eq!(made.uv, [[0.0, 0.5], [end, 0.5]], "{length} {tolerance}");
        assert_eq!(made.knots.last(), Some(&end));
        let [x, y, z, _] = made.points[made.points.len() - 1];
        assert!((x - length * end).abs() < 1e-9, "{x}");
        near([0.0, y, z], [0.0, 0.5, 0.0]);
    }
}

/// A piece is on the side of the line its own edge along it says, whichever parameter the line
/// holds and whichever way the edge runs. A piece bounded by the cubic of control points (0.1, 1),
/// (0.95, 2/3), (0.1, 1/3), (0.1, 0) and the line u = 0.1 bulges to u = 0.1 + 0.85 · 4/9 =
/// 0.4778 at most (3 t (1 − t)², t = 1/3); its control points reach 0.95, whose middle with 0.1
/// is past the line u = 1/2. No edge of it is on that line, so it is on neither side of it, and it
/// is past the line u = 0.1, its own.
#[test]
fn a_piece_is_on_the_side_its_edge_on_the_line_says() {
    let pieces = [
        (box_loop([[0.0, 1.0], [0.0, 5.0]]), Some(false)),
        (box_loop([[0.0, 1.0], [5.0, 15.0]]), Some(true)),
        (box_loop([[0.0, 1.0], [6.0, 15.0]]), None),
    ];
    let across = [[0.0, 5.0], [1.0, 5.0]];
    let exchanged = across.map(|[u, v]| [v, u]);
    for (piece, side) in &pieces {
        assert_eq!(past_line(&uses(piece), across), *side);
        assert_eq!(past_line(&uses(piece), [across[1], across[0]]), *side);
        // every edge given from its other end
        let back: Vec<(Curve2, bool)> = piece
            .iter()
            .map(|(pcurve, forward)| {
                let Curve2::Spline { knots, points } = pcurve else {
                    panic!("a spline");
                };
                let points = points.iter().rev().copied().collect();
                let knots = knots.clone();
                (Curve2::Spline { knots, points }, !forward)
            })
            .collect();
        assert_eq!(past_line(&uses(&back), across), *side);
        // u and v exchanged: a loop runs the other way round then
        let turned: Vec<(Curve2, bool)> = piece
            .iter()
            .rev()
            .map(|(pcurve, forward)| {
                let Curve2::Spline { knots, points } = pcurve else {
                    panic!("a spline");
                };
                let points = points.iter().map(|&[u, v]| [v, u]).collect();
                let knots = knots.clone();
                (Curve2::Spline { knots, points }, !forward)
            })
            .collect();
        assert_eq!(past_line(&uses(&turned), exchanged), *side);
    }
    assert_eq!(
        past_line(&uses(&pieces[0].0), [[0.0, 5.0], [1.0, 6.0]]),
        None
    );

    let bulge = Curve2::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![[0.1, 1.0], [0.95, 2.0 / 3.0], [0.1, 1.0 / 3.0], [0.1, 0.0]],
    };
    // up the bulge, counter-clockwise, and back down u = 0.1
    let piece = [(bulge, false), (line(&[[0.1, 1.0], [0.1, 0.0]]), true)];
    assert_eq!(past_line(&uses(&piece), [[0.5, 0.0], [0.5, 1.0]]), None);
    assert_eq!(
        past_line(&uses(&piece), [[0.1, 0.0], [0.1, 1.0]]),
        Some(true)
    );
}

/// The rational quarter turn's line at its middle: the arc's weights are the net's, so its points
/// are still on the circle, and a value a rounding off a knot is that knot.
#[test]
fn a_rational_parameter_line_keeps_its_weights() {
    let Surface::RationalSpline {
        u_knots, v_knots, ..
    } = quarter()
    else {
        panic!("a rational surface");
    };
    let end = |k: &[f64]| [k[0], k[k.len() - 1]];
    let on = [end(&u_knots), end(&v_knots)];
    for (held, axis) in [(Held::U, 0), (Held::V, 1)] {
        let at = f64::midpoint(on[axis][0], on[axis][1]);
        let line = parameter_line(&quarter(), &uses(&box_loop(on)), held, at)
            .unwrap()
            .unwrap();
        let curve = Curve::RationalSpline {
            knots: line.knots.clone(),
            homogeneous: line
                .points
                .iter()
                .map(|&[x, y, z, w]| [x * w, y * w, z * w, w])
                .collect(),
        };
        let (curve, surface) = (
            CurveEval::new(&curve).unwrap(),
            SurfaceEval::new(&quarter()).unwrap(),
        );
        for i in 0..=8 {
            let [a, b] = on[1 - axis];
            let t = a + (b - a) * f64::from(i) / 8.0;
            let uv = if axis == 0 { [at, t] } else { [t, at] };
            assert!(curve.point(t).unwrap().dist(surface.point(uv).unwrap()) < 1e-12);
        }
    }
}
