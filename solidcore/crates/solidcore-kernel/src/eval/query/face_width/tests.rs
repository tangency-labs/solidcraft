//! Faces whose largest circle is known in closed form.

use super::super::{strip_length, Edge, Face, FaceWidth, Loop, Query, Record, Use};
use crate::error::SolidError;
use crate::eval::{Curve2, Frame, Surface};
use crate::kernel::CancelToken;
use crate::math::det;

/// A straight trim from `a` to `b`.
fn line(a: [f64; 2], b: [f64; 2]) -> Curve2 {
    Curve2::Spline {
        knots: vec![0., 0., 1., 1.],
        points: vec![a, b],
    }
}

/// The trim round the circle about `c` of radius `r` from angle `from` through `turn`, under half
/// a turn: a rational quadratic arc.
fn arc(c: [f64; 2], r: f64, from: f64, turn: f64) -> Curve2 {
    let at = |angle: f64, r: f64| [c[0] + r * det::cos(angle), c[1] + r * det::sin(angle)];
    let w = det::cos(0.5 * turn);
    let ([ax, ay], [mx, my], [bx, by]) = (
        at(from, r),
        at(from + 0.5 * turn, r / w),
        at(from + turn, r),
    );
    Curve2::RationalSpline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        homogeneous: vec![[ax, ay, 1.], [mx * w, my * w, w], [bx, by, 1.]],
    }
}

/// The four quarters of a whole circle, counter-clockwise or clockwise.
fn circle(c: [f64; 2], r: f64, forward: bool) -> Vec<Curve2> {
    let quarter = std::f64::consts::FRAC_PI_2;
    let turn = if forward { quarter } else { -quarter };
    (0..4)
        .map(|i| arc(c, r, f64::from(i) * turn, turn))
        .collect()
}

/// The polygon through `corners`.
fn polygon(corners: &[[f64; 2]]) -> Vec<Curve2> {
    let next = corners.iter().cycle().skip(1);
    corners
        .iter()
        .zip(next)
        .map(|(a, b)| line(*a, *b))
        .collect()
}

/// The plane z = 0 turned out of the axes, so no coordinate is a round number.
fn plane() -> Surface {
    let (s, c) = det::sin_cos(0.3);
    Surface::Plane {
        origin: [3., -2., 7.],
        u_axis: [c, s, 0.],
        v_axis: [-s * c, c * c, s],
    }
}

/// A record of one face on `surface` with `loops`, a trim used twice where `seam` names its two
/// places in the first loop.
fn face(surface: Surface, loops: Vec<Vec<Curve2>>, seam: Option<[usize; 2]>) -> Query {
    let mut edges = Vec::new();
    let mut made = Vec::new();
    for (l, trims) in loops.into_iter().enumerate() {
        let mut uses = Vec::new();
        for (i, pcurve) in trims.into_iter().enumerate() {
            let again = seam.filter(|s| l == 0 && i == s[1]).map(|s| s[0]);
            let edge = again.unwrap_or(edges.len());
            if again.is_none() {
                edges.push(Edge {
                    curve: None,
                    interval: [0., 1.],
                    faces: vec![0],
                });
            }
            uses.push(Use {
                edge,
                forward: true,
                pcurve,
            });
        }
        made.push(Loop::Edges(uses));
    }
    Query::new(Record {
        edges,
        faces: vec![Face {
            deviation: Some(0.0),
            parameters: Some(surface.clone()),
            surface: Some(surface),
            domain: [[0., 1.], [0., 1.]],
            forward: Some(true),
            loops: made,
        }],
    })
}

fn width(q: &Query, limit: f64) -> FaceWidth {
    q.face_narrower_than(0, limit, None).unwrap().unwrap()
}

/// `got` is `want` to a millionth of it.
fn assert_near(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-6 * want, "{got} is not {want}");
}

/// A 0.01 by 100 strip is 0.01 wide, whatever its area, and the place given is its middle; a
/// square of the same area, 1 mm², is not narrow.
#[test]
fn a_long_strip_is_as_wide_as_its_short_side() {
    let strip = polygon(&[[0., 0.], [100., 0.], [100., 0.01], [0., 0.01]]);
    let q = face(plane(), vec![strip], None);
    let got = width(&q, 0.05);
    assert_near(got.width, 0.01);
    let middle = q.face_point(0, [50., 0.005]).unwrap();
    assert!((got.at - middle).length() < 1e-6, "{:?}", got.at);
    let square = polygon(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    let q = face(plane(), vec![square], None);
    assert_eq!(q.face_narrower_than(0, 0.05, None).unwrap(), None);
}

/// A strip of 1 mm² that is 0.01 wide is 100 long; without a width there is no length.
#[test]
fn a_strips_length_is_its_area_over_its_width() {
    assert_near(strip_length(1.0, 0.01).unwrap(), 100.0);
    for (area, width) in [(1.0, 0.0), (0.0, 0.0), (-1.0, 1.0), (f64::NAN, 1.0)] {
        assert_eq!(strip_length(area, width), None);
    }
}

/// Narrower than the limit is below it: a 0.9 mm square is not narrow at 0.9 and is at 1.
#[test]
fn the_limit_itself_is_not_narrow() {
    let square = polygon(&[[0., 0.], [0.9, 0.], [0.9, 0.9], [0., 0.9]]);
    let q = face(plane(), vec![square], None);
    assert_eq!(q.face_narrower_than(0, 0.05, None).unwrap(), None);
    assert_eq!(q.face_narrower_than(0, 0.9, None).unwrap(), None);
    assert_near(width(&q, 1.0).width, 0.9);
    // A limit far past the face's own size measures the same.
    assert_near(width(&q, 1e6).width, 0.9);
}

/// The largest circle in a right triangle of sides 3, 4 and 5 has radius (3 + 4 − 5) / 2 = 1.
#[test]
fn a_triangles_width_is_its_inscribed_circle() {
    let q = face(
        plane(),
        vec![polygon(&[[0., 0.], [0.04, 0.], [0., 0.03]])],
        None,
    );
    let got = width(&q, 0.05);
    assert_near(got.width, 0.02);
    let centre = q.face_point(0, [0.01, 0.01]).unwrap();
    assert!((got.at - centre).length() < 1e-7, "{:?}", got.at);
}

/// In a cross with arms `w` wide the largest circle touches nothing but the four corners that
/// point into it: radius w/√2.
#[test]
fn corners_that_point_into_the_face_hold_the_circle() {
    let (w, l) = (0.02, 1.0);
    let h = 0.5 * w;
    let cross = [
        [h, h],
        [h, l],
        [-h, l],
        [-h, h],
        [-l, h],
        [-l, -h],
        [-h, -h],
        [-h, -l],
        [h, -l],
        [h, -h],
        [l, -h],
        [l, h],
    ];
    let q = face(plane(), vec![polygon(&cross)], None);
    assert_near(width(&q, 0.05).width, w * std::f64::consts::SQRT_2);
    assert_eq!(q.face_narrower_than(0, 0.028, None).unwrap(), None);
}

/// In the bend of an L with arms `w` wide the circle touches both outer sides and the corner
/// between the inner ones: (w − r) √2 = r, wider than either arm.
#[test]
fn the_bend_of_an_l_is_wider_than_its_arms() {
    let (w, l) = (0.02, 3.0);
    let bend = [[0., 0.], [l, 0.], [l, w], [w, w], [w, l], [0., l]];
    let q = face(plane(), vec![polygon(&bend)], None);
    let root = std::f64::consts::SQRT_2;
    assert_near(width(&q, 0.05).width, 2.0 * w * root / (1.0 + root));
}

/// A flat ring between circles of radius 10 and 9.99 is 0.01 wide.
#[test]
fn a_flat_ring_is_as_wide_as_the_gap_between_its_circles() {
    let loops = vec![circle([4., 5.], 10., true), circle([4., 5.], 9.99, false)];
    let q = face(plane(), loops, None);
    assert_near(width(&q, 0.05).width, 0.01);
    assert_eq!(q.face_narrower_than(0, 0.0099, None).unwrap(), None);
}

/// A long narrow ring is measured in a search in step with its length: the circles of a ring 200 mm
/// across and 0.02 wide, 628 mm long, and of one ten times as large.
#[test]
fn a_large_thin_ring_is_measured() {
    for r in [100.0, 1000.0] {
        let loops = vec![circle([0., 0.], r, true), circle([0., 0.], r - 0.02, false)];
        let q = face(plane(), loops, None);
        assert_near(width(&q, 0.05).width, 0.02);
    }
}

/// A strip a hair narrower than the limit is measured as fast as any other, and one a hair wider
/// is not narrow: both edges of a ring 600 mm long, 1 nm either side of the limit.
#[test]
fn a_long_strip_as_wide_as_the_limit_but_for_a_hair_is_measured() {
    let ring = |gap: f64| {
        let loops = vec![
            circle([0., 0.], 100., true),
            circle([0., 0.], 100. - gap, false),
        ];
        face(plane(), loops, None)
    };
    let got = width(&ring(0.05 - 1e-6), 0.05);
    assert!((got.width - (0.05 - 1e-6)).abs() < 1e-8, "{}", got.width);
    let wider = ring(0.05 + 1e-6).face_narrower_than(0, 0.05, None);
    assert_eq!(wider.unwrap(), None);
}

/// A band between an S and the same S 0.01 higher is nowhere wider than that, and as wide where the
/// S runs level, though both edges meet their chords in the middle, running as at their ends. Three
/// of them in a row are one trim with knots.
#[test]
fn a_band_along_an_s_is_measured() {
    for count in [1, 3] {
        let far = 10.0 * f64::from(count);
        let mut s = vec![[0., 0.]];
        // The knot at each end of a cubic span three times, the first and the last once more.
        let mut knots = vec![0.0; 4];
        for i in 0..count {
            let x = 10.0 * f64::from(i);
            s.extend([[x + 10. / 3., 6.], [x + 20. / 3., -6.], [x + 10., 0.]]);
            knots.extend([f64::from(i + 1); 3]);
        }
        knots.push(f64::from(count));
        let back = s.iter().rev().map(|p| [p[0], p[1] + 0.01]).collect();
        let band = vec![
            Curve2::Spline {
                knots: knots.clone(),
                points: s,
            },
            line([far, 0.], [far, 0.01]),
            Curve2::Spline {
                knots,
                points: back,
            },
            line([0., 0.01], [0., 0.]),
        ];
        let got = width(&face(plane(), vec![band], None), 0.05).width;
        assert!((0.0095..=0.01 + 1e-9).contains(&got), "{got}");
    }
}

/// An edge that lies on its chord a quarter, half and three quarters of the way, but not between:
/// from (9, 0) to (19, 0) it runs over 320 t(1−t)(t−¼)(t−½)(t−¾), 1.13 mm to either side of it,
/// after 9 mm of a straight line. A band between it and the same edge 0.01 higher is 0.01 high
/// everywhere, so no circle on it is wider, and the straight part holds one as wide. The bulge is
/// under the middle of the edge, where the first circle is tried, and the other edge has it too.
#[test]
fn a_bulge_that_no_even_sample_shows_is_not_missed() {
    // In Bernstein form 320 t(1−t)(t−¼)(t−½)(t−¾) is 0, −6, 13, −13, 6, 0.
    let mut low: Vec<_> = (0..5).map(|i| [1.8 * f64::from(i), 0.]).collect();
    let bulge = [0., -6., 13., -13., 6., 0.];
    low.extend((0..6).zip(bulge).map(|(i, y)| [9. + 2. * f64::from(i), y]));
    let high: Vec<_> = low.iter().map(|p| [p[0], p[1] + 0.01]).collect();
    // The two parts of a trim of degree 5 meet at `m`.
    let knots = |m: f64| [vec![0.0; 6], vec![m; 5], vec![1.0; 6]].concat();
    let band = vec![
        Curve2::Spline {
            knots: knots(0.45),
            points: low.clone(),
        },
        line([19., 0.], [19., 0.01]),
        Curve2::Spline {
            knots: knots(0.55),
            points: high.iter().rev().copied().collect(),
        },
        line([0., 0.01], [0., 0.]),
    ];
    assert_near(width(&face(plane(), vec![band], None), 0.05).width, 0.01);
    // The same band as a surface between the two edges, its trims straight.
    let points = low.iter().zip(&high);
    let surface = Surface::Spline {
        u_knots: knots(0.45),
        v_knots: vec![0., 0., 1., 1.],
        points: points
            .map(|(a, b)| vec![[a[0], a[1], 0.], [b[0], b[1], 0.]])
            .collect(),
    };
    let all = polygon(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    assert_near(width(&face(surface, vec![all], None), 0.05).width, 0.01);
}

/// A square of 0.0505 with its right corners cut off in steps of 16° and a top that sags by 0.001
/// in its middle, all in one edge but the left side. The top is `0.0495 + 0.001 ((x − h) / w)²` up,
/// with `h` the middle and `w` half the length of the sag. A circle off the middle by `d` has only
/// `0.0505 − 2d` between the sides, and one of 0.0495 fits in the middle: so `d` is at most 0.0005
/// and the largest at most `0.001 (0.0005 / w)²` = 6.6e-7 larger. The straight line between the
/// ends of the top would leave room for 0.05: every part of an edge near a circle counts, not the
/// one alone whose straight line is the nearest.
#[test]
fn an_edge_that_sags_toward_the_circle_counts() {
    let (a, sag, step) = (0.0505, 0.001, 0.0017);
    let h = 0.5 * a;
    // No corner turns by the 18° at which an edge is halved, so that the edge is in one block.
    let turns = [16.0_f64, 32., 48., 64., 80.].map(f64::to_radians);
    let cut: f64 = turns.iter().map(|t| step * det::cos(*t)).sum();
    let over: f64 = turns.iter().map(|t| step * det::sin(*t)).sum();
    // The corners of the edge, and how far down the middle of the way to each is pulled.
    let mut way = vec![([a - cut, 0.], 0.)];
    let mut at = [a - cut, 0.];
    for t in turns {
        at = [at[0] + step * det::cos(t), at[1] + step * det::sin(t)];
        way.push((at, 0.));
    }
    at = [a, a - cut];
    way.push((at, 0.));
    for t in turns {
        at = [at[0] - step * det::sin(t), at[1] + step * det::cos(t)];
        way.push((at, 0.));
    }
    way.extend([([over, a], 2. * sag), ([0., a], 0.)]);
    let mut points = vec![[0., 0.]];
    let mut from = [0., 0.];
    for (to, down) in &way {
        points.push([0.5 * (from[0] + to[0]), 0.5 * (from[1] + to[1]) - down]);
        points.push(*to);
        from = *to;
    }
    // The middle of the edge, where the first circle is tried, is 0.5 / 0.897 of the way along the
    // bottom: at 0.02522, where the sides have room for 0.05.
    let mut knots = vec![0.; 3];
    for i in 0..way.len() - 1 {
        #[allow(clippy::cast_precision_loss)]
        let knot = 0.897 + 0.103 * i as f64 / (way.len() - 1) as f64;
        knots.extend([knot; 2]);
    }
    knots.extend([1.; 3]);
    let around = vec![Curve2::Spline { knots, points }, line([0., a], [0., 0.])];
    let got = width(&face(plane(), vec![around], None), 0.05).width;
    let off = 0.0005 / (h - over);
    let most = 0.0495 + sag * off * off;
    assert!((0.0495 - 1e-8..=most + 1e-9).contains(&got), "{got}");
}

/// A strip 0.03 wide with straight edges 40 mm long, lifted by 0.02 in the middle of one place: the
/// circle round the top of that is √(0.015² + 0.02²) = 0.025 from either edge, where the flat strip
/// has 0.015. The place is 3.75 mm long, and none of the halves, quarters and so on of the edges
/// falls on it: that the surface between them is not flat is what says to look there.
#[test]
fn a_strip_lifted_between_its_straight_edges_is_as_wide_as_there() {
    let (long, w, spans) = (40.0, 0.03, 32);
    let mut u_knots = vec![0.0; 3];
    u_knots.extend((1..spans).map(|i| f64::from(i) / f64::from(spans)));
    u_knots.extend([1.0; 3]);
    // On even knots a quadratic B-spline is 3/4 high in its middle, and 2v(1−v) is 1/2 there:
    // the one over the 22nd to the 24th span, whose middle is 22.5/32 of the way.
    let lift = 0.02 * 8. / 3.;
    let points = (0..34_u32)
        .map(|i| {
            let mean = 0.5 * (u_knots[i as usize + 1] + u_knots[i as usize + 2]);
            let z = if i == 23 { lift } else { 0. };
            let x = long * mean;
            vec![[x, 0., 0.], [x, 0.5 * w, z], [x, w, 0.]]
        })
        .collect();
    let surface = Surface::Spline {
        u_knots,
        v_knots: vec![0., 0., 0., 1., 1., 1.],
        points,
    };
    let all = polygon(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    let q = face(surface, vec![all], None);
    assert_eq!(q.face_narrower_than(0, 0.04, None).unwrap(), None);
    let got = width(&q, 0.2);
    assert_near(got.width, 0.05);
    let top = q.face_point(0, [22.5 / 32., 0.5]).unwrap();
    assert!((got.at - top).length() < 1e-3, "{:?}", got.at);
}

/// A strip with a round place in it is as wide as that place: not narrow when it is wider than
/// the limit, however little of the strip it takes.
#[test]
fn one_wide_place_in_a_long_strip_counts() {
    // A strip 0.01 wide and 60 long with a disc of radius 0.1 on its middle line, off its
    // middle.
    let (h, r, x) = (0.005_f64, 0.1_f64, 13.7);
    let a = det::asin(h / r);
    let e = r * det::cos(a);
    let half = std::f64::consts::PI - 2.0 * a;
    let c = [x, h];
    let strip = vec![
        line([0., 0.], [x - e, 0.]),
        arc(c, r, std::f64::consts::PI + a, 0.5 * half),
        arc(c, r, std::f64::consts::PI + a + 0.5 * half, 0.5 * half),
        line([x + e, 0.], [60., 0.]),
        line([60., 0.], [60., 2. * h]),
        line([60., 2. * h], [x + e, 2. * h]),
        arc(c, r, a, 0.5 * half),
        arc(c, r, a + 0.5 * half, 0.5 * half),
        line([x - e, 2. * h], [0., 2. * h]),
        line([0., 2. * h], [0., 0.]),
    ];
    let q = face(plane(), vec![strip], None);
    assert_eq!(q.face_narrower_than(0, 0.05, None).unwrap(), None);
    let got = width(&q, 0.3);
    assert_near(got.width, 2.0 * r);
    let centre = q.face_point(0, c).unwrap();
    assert!((got.at - centre).length() < 1e-6, "{:?}", got.at);
}

/// The band round a disc of radius 10 and height 0.01 is 0.01 wide: its seam does not bound it.
/// With the seam as a boundary the circles would stop at it, and be no larger; a whole tube is
/// what tells them apart.
#[test]
fn a_band_round_a_cylinder_is_as_wide_as_it_is_high() {
    let turn = std::f64::consts::TAU;
    let band = |r: f64, h: f64| {
        let surface = Surface::Cylinder {
            frame: Frame {
                origin: [1., 2., 3.],
                x_axis: [0., 1., 0.],
                y_axis: [0., 0., 1.],
            },
            radius: r,
        };
        let trims = vec![
            line([0., 0.], [turn, 0.]),
            line([turn, 0.], [turn, h]),
            line([turn, h], [0., h]),
            line([0., h], [0., 0.]),
        ];
        face(surface, vec![trims], Some([1, 3]))
    };
    let got = width(&band(10., 0.01), 0.05);
    assert_near(got.width, 0.01);
    assert!((got.at.x - 1.005).abs() < 1e-9, "{:?}", got.at);
    // A tube 0.04 round and 5 long: its ends are 5 apart, and nothing else bounds it.
    assert_eq!(
        band(0.02, 5.).face_narrower_than(0, 0.05, None).unwrap(),
        None
    );
}

/// A quarter of a cylinder of radius 0.02, 5 long: the circle round the middle line touches both
/// sides an eighth of a turn away, 2 r sin(π/16 · 2) = 2 r sin(22.5°) straight through space.
#[test]
fn a_bent_strip_is_measured_straight_through_space() {
    let (r, quarter) = (0.02, std::f64::consts::FRAC_PI_2);
    let surface = Surface::Cylinder {
        frame: Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        radius: r,
    };
    let strip = polygon(&[[0., 0.], [quarter, 0.], [quarter, 5.], [0., 5.]]);
    let q = face(surface, vec![strip], None);
    let want = 2.0 * (2.0 * r * det::sin(0.25 * quarter));
    assert_near(width(&q, 0.05).width, want);
}

/// A strip between a straight line and one a quarter of a turn on at the far end: across it the
/// straight lines are 0.01 long at the ends and 0.01/√2 in the middle, so its width lies between
/// the line 0.01 from an end and the end's own.
#[test]
fn a_twisted_strip_is_as_wide_as_its_widest_place() {
    let (w, l) = (0.01, 5.0);
    let surface = Surface::Spline {
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: vec![
            vec![[0., 0., 0.], [0., w, 0.]],
            vec![[l, 0., 0.], [l, 0., w]],
        ],
    };
    let strip = polygon(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    let q = face(surface, vec![strip], None);
    let across = |t: f64| w * ((1. - t) * (1. - t) + t * t).sqrt();
    let got = width(&q, 0.05).width;
    assert!(got <= w && got >= across(w / l), "{got}");
}

/// A cap of a ball of radius 0.05 out to 0.3 radians from its pole: from the middle to its rim is
/// 2 r sin(0.15), and the pole itself bounds nothing.
#[test]
fn a_poles_edge_bounds_nothing() {
    let (r, open) = (0.05, 0.3);
    let surface = Surface::Sphere {
        frame: Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        radius: r,
    };
    let (turn, top) = (std::f64::consts::TAU, std::f64::consts::FRAC_PI_2);
    let cap = vec![
        line([0., top - open], [turn, top - open]),
        line([turn, top - open], [turn, top]),
        line([turn, top], [0., top]),
        line([0., top], [0., top - open]),
    ];
    let q = face(surface.clone(), vec![cap], Some([1, 3]));
    let got = width(&q, 0.05).width;
    let want = 2.0 * (2.0 * r * det::sin(0.5 * open));
    assert!((got - want).abs() < 1e-4 * want, "{got} is not {want}");
    // The whole ball has no boundary at all.
    let ball = face(surface, Vec::new(), None);
    assert_eq!(ball.face_narrower_than(0, 1e6, None).unwrap(), None);
}

/// An edge is left out for being a pole, never for being short: a square and a disc smaller than a
/// thousandth of a micrometre, and a spline patch of that size whose lines are all so short, keep
/// their boundary and measure what they are.
#[test]
fn edges_however_short_bound_a_face() {
    let side = 5e-7;
    let corners = [[0., 0.], [side, 0.], [side, side], [0., side]];
    let square = face(plane(), vec![polygon(&corners)], None);
    assert_near(width(&square, 0.05).width, side);
    let disc = face(plane(), vec![circle([0.2, 0.1], 0.4 * side, true)], None);
    assert_near(width(&disc, 0.05).width, 0.8 * side);
    let at = |[x, y]: [f64; 2]| [x, y, 0.];
    let patch = Surface::Spline {
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: vec![
            vec![at(corners[0]), at(corners[3])],
            vec![at(corners[1]), at(corners[2])],
        ],
    };
    let all = polygon(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
    assert_near(width(&face(patch, vec![all], None), 0.05).width, side);
}

/// A face known to within a deviation of its net: each distance on it may be twice that off, so a
/// strip gives four times the deviation away, and one wider than the limit by less than that is not
/// called wide. A larger deviation still tells a strip far from the limit, on either side; one so
/// near that it could be either is refused, and so is a face whose deviation is not known.
#[test]
fn a_faces_deviation_counts_against_its_width() {
    let narrower = |wide: f64, deviation: Option<f64>| {
        let trims = polygon(&[[0., 0.], [5., 0.], [5., wide], [0., wide]]);
        let mut record = face(plane(), vec![trims], None).record().clone();
        record.faces[0].deviation = deviation;
        Query::new(record).face_narrower_than(0, 0.05, None)
    };
    let width = |wide, deviation| narrower(wide, Some(deviation)).unwrap().unwrap().width;
    assert_near(width(0.01, 1e-5), 0.01 - 4e-5);
    assert_eq!(narrower(0.05 + 3e-5, Some(0.0)).unwrap(), None);
    assert_near(width(0.05 + 3e-5, 1e-5), 0.05 - 1e-5);
    assert_eq!(narrower(0.05 + 5e-5, Some(1e-5)).unwrap(), None);
    // 4 d is a twentieth of the limit at 6.25e-4: past that a strip within it is refused.
    assert_near(width(0.049, 6.2e-4), 0.049 - 4.0 * 6.2e-4);
    assert_near(width(0.04, 1e-3), 0.04 - 4e-3);
    assert_near(width(1e-3, 1e-3), 0.0);
    assert_eq!(narrower(0.06, Some(1e-3)).unwrap(), None);
    for (wide, deviation) in [
        (0.049, Some(6.3e-4)),
        (0.047, Some(1e-3)),
        (0.053, Some(1e-3)),
        (0.01, Some(1.0)),
        (0.01, None),
        (0.01, Some(-1e-9)),
        (0.01, Some(f64::NAN)),
        (0.01, Some(f64::INFINITY)),
    ] {
        let refused = narrower(wide, deviation);
        assert!(
            matches!(refused, Err(SolidError::Unsupported { .. })),
            "{wide} {deviation:?}: {refused:?}"
        );
    }
}

/// Cancelled at any of its polls, the search ends there and says so, also in its second part,
/// whose other refusals leave the answer of the first.
#[test]
fn the_search_stops_where_it_is_cancelled() {
    let triangle = polygon(&[[0., 0.], [0.03, 0.], [0., 0.04]]);
    let q = face(plane(), vec![triangle], None);
    let count = CancelToken::after_polls(u64::MAX);
    let whole = q.face_narrower_than(0, 0.05, Some(&count)).unwrap();
    assert_eq!(whole, Some(width(&q, 0.05)));
    let polls = count.polls().unwrap();
    assert!(polls > 20, "only {polls} polls");
    for n in 1..=polls {
        let stopped = q.face_narrower_than(0, 0.05, Some(&CancelToken::after_polls(n)));
        assert!(
            matches!(stopped, Err(SolidError::Cancelled { .. })),
            "poll {n} of {polls}: {stopped:?}"
        );
    }
    // A whole ball has no boundary to look along, and is not measured either once cancelled.
    let ball = Surface::Sphere {
        frame: Frame {
            origin: [0., 0., 0.],
            x_axis: [1., 0., 0.],
            y_axis: [0., 1., 0.],
        },
        radius: 1.0,
    };
    let ball = face(ball, Vec::new(), None);
    let stopped = ball.face_narrower_than(0, 0.05, Some(&CancelToken::after_polls(1)));
    assert!(
        matches!(stopped, Err(SolidError::Cancelled { .. })),
        "{stopped:?}"
    );
}

/// Far from the origin the width is still that of the face: rounding there is 2e-12 mm.
#[test]
fn a_strip_far_from_the_origin_measures_the_same() {
    let surface = Surface::Plane {
        origin: [1e4, -1e4, 1e4],
        u_axis: [0.6, 0.8, 0.],
        v_axis: [-0.8, 0.6, 0.],
    };
    let strip = polygon(&[[0., 0.], [5., 0.], [5., 0.01], [0., 0.01]]);
    let q = face(surface, vec![strip], None);
    assert_near(width(&q, 0.05).width, 0.01);
}

/// A limit that is no length, a face that is not there and a surface that cannot be read are
/// refused.
#[test]
fn what_cannot_be_measured_is_refused() {
    let q = face(
        plane(),
        vec![polygon(&[[0., 0.], [1., 0.], [1., 1.]])],
        None,
    );
    for limit in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            q.face_narrower_than(0, limit, None),
            Err(SolidError::InvalidInput { .. })
        ));
    }
    assert!(matches!(
        q.face_narrower_than(1, 1.0, None),
        Err(SolidError::InvalidInput { .. })
    ));
    let mut record = q.record().clone();
    record.faces[0].parameters = None;
    assert!(matches!(
        Query::new(record).face_narrower_than(0, 1.0, None),
        Err(SolidError::Unsupported { .. })
    ));
    let mut record = q.record().clone();
    record.faces[0].loops = vec![Loop::Edges(vec![Use {
        edge: 0,
        forward: true,
        pcurve: line([f64::NAN, 0.], [1., 0.]),
    }])];
    assert!(matches!(
        Query::new(record).face_narrower_than(0, 1.0, None),
        Err(SolidError::Unsupported { .. })
    ));
}
