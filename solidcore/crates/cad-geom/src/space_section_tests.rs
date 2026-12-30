//! The maths of a closed loft section drawn in space ([`crate::space_section`]): its frame, its
//! spans projected on their own parameter, and the part of a span under a cut piece.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_values::{Plane, Seg2, Vec2, Vec3};

use crate::bezier::{HPoint, SpaceBezier};
use crate::ellipse_distance::Cancelled;
use crate::path::{PathSpan, rotate_about};
use crate::profile::Seg2Geom;
use crate::sketch::plane_normal;
use crate::space_section::{
    FrameRefusal, close_joints, farthest_along, farthest_off, frame_section, frame_spans,
    has_rational, loops_inside, one_curve_runs, onto_plane, points_on_one_line, section_frame,
    section_in_frame, short_segment, span_beziers, span_in_frame, span_part, span_parts,
    vector_area, vector_area_and_rounding,
};
use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};

/// The point of `span` at its own parameter `t`: a line and an arc linear in `t` (by length and
/// by angle), a Bézier span by de Casteljau.
fn at(span: &PathSpan, t: f64) -> Vec3 {
    match *span {
        PathSpan::Line { a, b } => a.lerp(b, t),
        PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        } => rotate_about(a, center, axis, angle * t),
        PathSpan::Bezier(b) => b.point(t).unwrap(),
        PathSpan::Curve { .. } => unreachable!("not a frame span"),
    }
}

fn in_frame(frame: &Plane, p: Vec3) -> Vec2 {
    let d = p - frame.origin;
    Vec2::new(d.dot(frame.x), d.dot(frame.y))
}

fn line(a: [f64; 3], b: [f64; 3]) -> PathSpan {
    PathSpan::Line {
        a: Vec3::new(a[0], a[1], a[2]),
        b: Vec3::new(b[0], b[1], b[2]),
    }
}

/// A 20 × 20 square 5 above XY, wound counter-clockwise seen from above: its frame is its own
/// plane, through its centre, normal +z, x towards its start; the issue's quad, its corners
/// alternately 4 up, gets the mean plane z = 2 through the same corners' centre.
#[test]
fn a_closed_sections_frame_is_the_mean_plane_of_its_control_points() {
    let square = [
        line([0.0, 0.0, 5.0], [20.0, 0.0, 5.0]),
        line([20.0, 0.0, 5.0], [20.0, 20.0, 5.0]),
        line([20.0, 20.0, 5.0], [0.0, 20.0, 5.0]),
        line([0.0, 20.0, 5.0], [0.0, 0.0, 5.0]),
    ];
    let f = section_frame(&square).unwrap();
    assert!(f.origin.dist(Vec3::new(10.0, 10.0, 5.0)) < 1e-12, "{f:?}");
    assert!(plane_normal(&f).dist(Vec3::Z) < 1e-12, "{f:?}");
    let start = in_frame(&f, Vec3::new(0.0, 0.0, 5.0));
    assert!(
        start.y.abs() < 1e-12 && start.x > 0.0,
        "x runs towards the start: {start:?}"
    );
    let quad = [
        line([0.0, 0.0, 0.0], [20.0, 0.0, 4.0]),
        line([20.0, 0.0, 4.0], [20.0, 20.0, 0.0]),
        line([20.0, 20.0, 0.0], [0.0, 20.0, 4.0]),
        line([0.0, 20.0, 4.0], [0.0, 0.0, 0.0]),
    ];
    let f = section_frame(&quad).unwrap();
    assert!(f.origin.dist(Vec3::new(10.0, 10.0, 2.0)) < 1e-12, "{f:?}");
    assert!(plane_normal(&f).dist(Vec3::Z) < 1e-12, "{f:?}");
    // Out and back along one line: no area.
    let flat = [
        line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        line([10.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    assert!(section_frame(&flat).is_none());
}

/// Every frame span projects to a plane segment of the same parameter: a line, an arc square to
/// the frame (a circle there), an arc leaning to it (quarter-turn conics, an ellipse there), a
/// cubic and a rational quadratic, each checked at nine parameters against its own point.
#[test]
fn frame_spans_project_on_their_own_parameter() {
    let frame = Plane {
        origin: Vec3::new(1.0, 2.0, 3.0),
        x: Vec3::X,
        y: Vec3::Y,
    };
    let flat_arc = PathSpan::Arc {
        a: Vec3::new(11.0, 2.0, 3.0),
        center: Vec3::new(1.0, 2.0, 3.0),
        axis: Vec3::Z * -1.0,
        angle: 1.5 * PI,
    };
    let tilt = Vec3::new(1.0, 0.0, 1.0).normalized().unwrap();
    let leaning = PathSpan::Arc {
        a: Vec3::new(0.0, 10.0, 0.0),
        center: Vec3::ZERO,
        axis: tilt,
        angle: 1.9 * PI,
    };
    let cubic = PathSpan::Bezier(
        SpaceBezier::cubic([
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 5.0, 2.0),
            Vec3::new(7.0, -5.0, -1.0),
            Vec3::new(10.0, 0.0, 4.0),
        ])
        .unwrap(),
    );
    let rational = PathSpan::Bezier(
        SpaceBezier::new(&[
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(5.0, 5.0, 3.0), 3.0),
            HPoint::weighted(Vec3::new(10.0, 0.0, 0.0), 4.0),
        ])
        .unwrap(),
    );
    let given = [
        line([0.0, 0.0, 9.0], [4.0, 3.0, -2.0]),
        flat_arc,
        leaning,
        cubic,
        rational,
    ];
    let spans = frame_spans(&given, &frame).unwrap();
    // The leaning arc, of 1.9π, is four conics of at most a quarter turn.
    assert_eq!(spans.len(), 1 + 1 + 4 + 1 + 1);
    assert!(matches!(spans[1], PathSpan::Arc { .. }));
    for s in &spans {
        let seg = span_in_frame(s, &frame).unwrap();
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let want = in_frame(&frame, at(s, t));
            assert!(
                seg.point_at(t).dist(want) < 1e-9,
                "{s:?} at {t}: {:?} vs {want:?}",
                seg.point_at(t)
            );
        }
    }
    // The leaning arc's conics run through the arc itself.
    for s in &spans[2..6] {
        let p = at(s, 0.37);
        assert!(
            (p.len() - 10.0).abs() < 1e-9 && p.dot(tilt).abs() < 1e-9,
            "{p:?}"
        );
    }
    // The rational quadratic in standard form: the same end points, weight 3 / √4.
    let PathSpan::Bezier(b) = spans[7] else {
        panic!("{:?}", spans[7])
    };
    let w: Vec<f64> = b.ctrl().iter().map(|q| q.w).collect();
    assert_eq!(w, [1.0, 1.5, 1.0]);
    // A rational cubic has no plane segment on its parameter.
    let rational_cubic = PathSpan::Bezier(
        SpaceBezier::new(&[
            HPoint::weighted(Vec3::ZERO, 1.0),
            HPoint::weighted(Vec3::X, 2.0),
            HPoint::weighted(Vec3::Y, 1.0),
            HPoint::weighted(Vec3::Z, 1.0),
        ])
        .unwrap(),
    );
    assert!(frame_spans(&[rational_cubic], &frame).is_none());
}

/// The part of a span under a cut piece of its projection is the span between the parameters
/// of the piece's ends, exactly, run as the piece runs: a line's middle forwards and backwards,
/// a cubic's middle (its ends the cubic's own points there), and a quarter of a full circle
/// across the circle's start.
#[test]
fn a_spans_part_is_the_span_between_the_cut_pieces_ends() {
    let frame = Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Y,
    };
    let l = line([0.0, 0.0, 0.0], [10.0, 0.0, 5.0]);
    let given = span_in_frame(&l, &frame).unwrap();
    let (a, b) = (Vec2::new(2.0, 0.0), Vec2::new(7.0, 0.0));
    let PathSpan::Line { a: p, b: q } = span_part(&l, &given, &Seg2::Line { a, b }).unwrap() else {
        panic!()
    };
    assert!(p.dist(Vec3::new(2.0, 0.0, 1.0)) < 1e-12 && q.dist(Vec3::new(7.0, 0.0, 3.5)) < 1e-12);
    let PathSpan::Line { a: p, b: q } = span_part(&l, &given, &Seg2::Line { a: b, b: a }).unwrap()
    else {
        panic!()
    };
    assert!(p.dist(Vec3::new(7.0, 0.0, 3.5)) < 1e-12 && q.dist(Vec3::new(2.0, 0.0, 1.0)) < 1e-12);

    let cubic = PathSpan::Bezier(
        SpaceBezier::cubic([
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 5.0, 2.0),
            Vec3::new(7.0, 5.0, -1.0),
            Vec3::new(10.0, 0.0, 4.0),
        ])
        .unwrap(),
    );
    let given = span_in_frame(&cubic, &frame).unwrap();
    let piece = given.part(0.25, 0.6);
    let part = span_part(&cubic, &given, &piece).unwrap();
    assert!(
        part.start().dist(at(&cubic, 0.25)) < 1e-9 && part.end().dist(at(&cubic, 0.6)) < 1e-9,
        "{part:?}"
    );
    assert!(at(&part, 0.5).dist(at(&cubic, 0.425)) < 1e-9);

    let circle = PathSpan::Arc {
        a: Vec3::new(10.0, 0.0, 0.0),
        center: Vec3::ZERO,
        axis: Vec3::Z,
        angle: TAU,
    };
    let given = span_in_frame(&circle, &frame).unwrap();
    let across = Seg2::Arc {
        center: Vec2::ZERO,
        radius: 10.0,
        start: -0.25 * FRAC_PI_2,
        sweep: FRAC_PI_2,
    };
    let PathSpan::Arc { a, angle, .. } = span_part(&circle, &given, &across).unwrap() else {
        panic!()
    };
    assert!((angle - FRAC_PI_2).abs() < 1e-12, "{angle}");
    let want = rotate_about(
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::ZERO,
        Vec3::Z,
        -0.25 * FRAC_PI_2,
    );
    assert!(a.dist(want) < 1e-9, "{a:?}");
    // A piece off the span's projection has no part.
    let off = Seg2::Line {
        a: Vec2::new(0.0, 0.0),
        b: Vec2::new(0.0, 0.0),
    };
    assert!(span_part(&l, &span_in_frame(&l, &frame).unwrap(), &off).is_none());
}

/// A closed section in its frame: each span with the given span it comes from and its
/// projection; refused where the control points enclose no area, or a span stands square to the
/// frame (a square with its two opposite sides raised 5 on posts: its mean plane is level, and
/// the posts project to points).
#[test]
fn a_framed_section_says_why_it_has_no_frame() {
    let square = [
        line([0.0, 0.0, 0.0], [20.0, 0.0, 4.0]),
        line([20.0, 0.0, 4.0], [20.0, 20.0, 0.0]),
        PathSpan::Arc {
            a: Vec3::new(20.0, 20.0, 0.0),
            center: Vec3::new(10.0, 20.0, 0.0),
            axis: Vec3::Y * -1.0,
            angle: PI,
        },
        line([0.0, 20.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    let f = frame_section(&square).unwrap();
    // The half circle stands up out of the mean plane: two conics.
    assert_eq!(f.of, [0, 1, 2, 2, 3]);
    assert_eq!(f.spans.len(), f.segs.len());
    let posts: Vec<[f64; 3]> = vec![
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 0.0, 5.0],
        [10.0, 10.0, 5.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 10.0, 5.0],
        [0.0, 0.0, 5.0],
        [0.0, 0.0, 0.0],
    ];
    let raised: Vec<PathSpan> = posts.windows(2).map(|w| line(w[0], w[1])).collect();
    assert_eq!(frame_section(&raised), Err(FrameRefusal::Square(1)));
    let flat = [
        line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        line([10.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    assert_eq!(frame_section(&flat), Err(FrameRefusal::NoArea));
    let lost = [
        line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        line([10.0, 0.0, 0.0], [5.0, f64::NAN, 0.0]),
        line([5.0, 8.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    assert_eq!(frame_section(&lost), Err(FrameRefusal::NotFinite));
}

/// A flat loop is measured against a plane by its control points, an arc's as its conics', and
/// another loop is put in that plane as [`frame_section`] puts a section in its own frame: a
/// square's frame holds a circle inside it, which stays a circle there.
#[test]
fn a_loop_is_framed_in_another_loops_plane() {
    let square = [
        line([-10.0, -10.0, 3.0], [10.0, -10.0, 3.0]),
        line([10.0, -10.0, 3.0], [10.0, 10.0, 3.0]),
        line([10.0, 10.0, 3.0], [-10.0, 10.0, 3.0]),
        line([-10.0, 10.0, 3.0], [-10.0, -10.0, 3.0]),
    ];
    let frame = section_frame(&square).unwrap();
    assert!(farthest_off(&square, &frame, 1e-5).unwrap() < 1e-12);
    // The circle of radius 5 about the z axis, in z = 3 and, leaning, through z = 3 at its ends.
    let circle = |axis: Vec3| {
        [PathSpan::Arc {
            a: Vec3::new(5.0, 0.0, 3.0),
            center: Vec3::new(0.0, 0.0, 3.0),
            axis,
            angle: TAU,
        }]
    };
    let flat = circle(Vec3::new(0.0, 0.0, 1.0));
    assert!(farthest_off(&flat, &frame, 1e-5).unwrap() < 1e-12);
    let f = section_in_frame(&flat, &frame).unwrap();
    assert!(f.of.iter().all(|k| *k == 0), "{:?}", f.of);
    let area: f64 = f.segs.iter().map(Seg2Geom::area_term).sum();
    assert!((area.abs() - 25.0 * PI).abs() < 1e-9, "area {area}");
    for (seg, span) in f.segs.iter().zip(&f.spans) {
        for t in [0.0, 0.3, 1.0] {
            let p = in_frame(&frame, at(span, t));
            assert!((p.len() - 5.0).abs() < 1e-9, "on the circle: {p:?}");
            let q = seg.point_at(t);
            assert!(
                (q - p).len() < 1e-9,
                "projected on its own parameter: {q:?} vs {p:?}"
            );
        }
    }
    // Tipped about the x axis by 0.1 rad, the circle rises 5·sin 0.1 off the plane.
    let leaning = circle(Vec3::new(
        0.0,
        -0.099_833_416_646_828_15,
        0.995_004_165_278_025_8,
    ));
    let off = farthest_off(&leaning, &frame, 1e-5).unwrap();
    assert!(off > 0.49, "{off}");
    let nan = [line([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0])];
    assert!(farthest_off(&nan, &frame, 1e-5).is_none());
    assert!(matches!(
        section_in_frame(&nan, &frame),
        Err(FrameRefusal::NotFinite)
    ));
}

/// How far curves reach along a direction, never less than they do. A parabola along x,
/// `x(t) = 1 - 4 (t - 65/128)²` (controls -0.031494140625, 1.999755859375, 0.031005859375), is
/// farthest, 1, between two of 65 samples, which reach only 0.999755859375 (at t = 1/2): its
/// reach is 1. A circle of radius 5 about (1, 2, 0) reaches 0.6 + 1.6 + 5 = 7.2 along
/// (0.6, 0.8, 0). The cubic (0, 0), (1, 3), (2, 1), (3, 0) is at height t (1 - t) (9 - 6t),
/// highest at t = (5 - √7)/6. Each is within 1e-12 of its reach and not below it.
#[test]
fn curves_reach_along_a_direction_as_far_as_their_farthest_point() {
    let flat = |seg: Seg2| PathSpan::Curve {
        plane: Plane::XY,
        seg,
    };
    let parabola = flat(Seg2::Conic {
        a: Vec2::new(-0.031_494_140_625, 0.0),
        apex: Vec2::new(1.999_755_859_375, 0.5),
        b: Vec2::new(0.031_005_859_375, 1.0),
        w: 1.0,
    });
    let x = Vec3::new(1.0, 0.0, 0.0);
    let got = farthest_along(&[parabola], Vec3::ZERO, x).unwrap();
    assert!((0.0..1e-12).contains(&(got - 1.0)), "{got}");
    let circle = PathSpan::Arc {
        a: Vec3::new(6.0, 2.0, 0.0),
        center: Vec3::new(1.0, 2.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: TAU,
    };
    let got = farthest_along(&[circle], Vec3::ZERO, Vec3::new(0.6, 0.8, 0.0)).unwrap();
    assert!((-1e-15..1e-12).contains(&(got - 7.2)), "{got}");
    let cubic = flat(Seg2::Cubic {
        p0: Vec2::new(0.0, 0.0),
        p1: Vec2::new(1.0, 3.0),
        p2: Vec2::new(2.0, 1.0),
        p3: Vec2::new(3.0, 0.0),
    });
    let t = (5.0 - 7f64.sqrt()) / 6.0;
    let want = t * (1.0 - t) * (9.0 - 6.0 * t);
    let got = farthest_along(&[cubic, parabola], Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0)).unwrap();
    assert!((-1e-15..1e-12).contains(&(got - want)), "{got} vs {want}");
    let nan = [line([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0])];
    assert!(farthest_along(&nan, Vec3::ZERO, x).is_none());
}

/// Joints of a closed loop no wider than the given distance are closed by the control point of
/// the segment after (of the one before when that is an arc); a wider one, or one between two
/// arcs, is left open.
#[test]
fn a_loops_joints_close_within_a_distance() {
    let l = |a: [f64; 2], b: [f64; 2]| Seg2::Line {
        a: Vec2::new(a[0], a[1]),
        b: Vec2::new(b[0], b[1]),
    };
    let mut square = [
        l([0.0, 0.0], [10.0, 0.0]),
        l([10.0, 1e-5], [10.0, 10.0]),
        l([10.0, 10.0], [0.0, 10.0]),
        l([0.0, 10.0], [0.0, -1e-5]),
    ];
    assert!(close_joints(&mut square, 2e-5));
    for (i, s) in square.iter().enumerate() {
        assert_eq!(s.end(), square[(i + 1) % 4].start(), "joint {i}");
    }
    assert_eq!(
        square[1].end(),
        Vec2::new(10.0, 10.0),
        "only the end at the gap moves"
    );
    let mut wide = [l([0.0, 0.0], [10.0, 0.0]), l([10.0, 1e-4], [0.0, 0.0])];
    assert!(!close_joints(&mut wide, 2e-5));
    // A half circle after a line: the line's end moves to the arc's start.
    let half = Seg2::Arc {
        center: Vec2::ZERO,
        radius: 5.0,
        start: 0.0,
        sweep: PI,
    };
    let mut d = [l([-5.0, 0.0], [5.0, 1e-6]), half];
    assert!(close_joints(&mut d, 2e-5));
    assert_eq!(d[0].end(), half.start());
    assert_eq!(d[1], half);
    // Two arcs can move neither end: a gap of rounding between them stays, a wider one is open.
    let arcs = |dy: f64| {
        [
            half,
            Seg2::Arc {
                center: Vec2::new(0.0, dy),
                radius: 5.0,
                start: PI,
                sweep: PI,
            },
        ]
    };
    let mut near = arcs(1e-9);
    assert!(close_joints(&mut near, 2e-5), "a gap of rounding");
    assert_eq!(near, arcs(1e-9), "the arcs stay as they are");
    assert!(!close_joints(&mut arcs(1e-5), 2e-5), "two arcs cannot meet");
    // A full circle from an angle whose turn does not come back to the same bits.
    let circle = Seg2::Arc {
        center: Vec2::new(3.0, -2.0),
        radius: 7.0,
        start: 0.1,
        sweep: TAU,
    };
    assert!(circle.end().dist(circle.start()) < 1e-12);
    assert!(close_joints(&mut [circle], 2e-5), "its own seam");
}

/// A span whose projection touches itself: the cubic (0,0)(7,7)(0,−7)(3,0) passes (3,0) at
/// t = ½ and ends there, rising 9 along z. Its whole part reaches its end, 9 up, not the
/// touching point 4.5 up; its first half stops there.
#[test]
fn a_part_of_a_span_that_touches_itself_ends_where_it_does() {
    let span = PathSpan::Bezier(
        SpaceBezier::cubic([
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(7.0, 7.0, 3.0),
            Vec3::new(0.0, -7.0, 6.0),
            Vec3::new(3.0, 0.0, 9.0),
        ])
        .unwrap(),
    );
    let frame = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let given = span_in_frame(&span, &frame).unwrap();
    assert!(
        given.point_at(0.5).dist(given.end()) < 1e-12,
        "it touches itself"
    );
    for (what, part, z) in [
        ("whole", given, 9.0),
        ("first half", given.part(0.0, 0.5), 4.5),
        ("whole, backwards", given.reversed(), 0.0),
        // Its ends meet in the frame: only the way it runs tells which is which.
        ("second half", given.part(0.5, 1.0), 9.0),
        (
            "second half, backwards",
            given.part(0.5, 1.0).reversed(),
            4.5,
        ),
    ] {
        let got = span_part(&span, &given, &part).unwrap();
        assert!(
            (at(&got, 1.0).z - z).abs() < 1e-9,
            "{what}: ends at {:?}",
            at(&got, 1.0)
        );
    }
}

/// A section's frame is square to the area its curves enclose, not their control polygon's: a
/// cubic (0,0)(10,10)(0,20)(10,0) closed by a line encloses 45 mm² though its control polygon
/// crosses itself to none; a planar loop of a half circle and its diameter, in a plane tipped
/// 45° about y, gets that plane exactly.
#[test]
fn a_sections_frame_is_square_to_the_area_its_curves_enclose() {
    let cubic = PathSpan::Bezier(
        SpaceBezier::cubic([
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(0.0, 20.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
        ])
        .unwrap(),
    );
    let section = [cubic, line([10.0, 0.0, 0.0], [0.0, 0.0, 0.0])];
    let area = vector_area(&section, Vec3::new(3.0, 4.0, 0.0)).unwrap();
    assert!(
        (area.z + 45.0).abs() < 1e-9 && area.x.abs() < 1e-12 && area.y.abs() < 1e-12,
        "{area:?}"
    );
    let f = frame_section(&section).unwrap();
    assert!(
        plane_normal(&f.frame).dist(Vec3::new(0.0, 0.0, -1.0)) < 1e-12,
        "{:?}",
        f.frame
    );
    let enclosed: f64 = f.segs.iter().map(Seg2Geom::area_term).sum();
    assert!((enclosed - 45.0).abs() < 1e-9, "{enclosed}");

    let s = std::f64::consts::FRAC_1_SQRT_2;
    let tipped = Plane {
        origin: Vec3::new(1.0, 2.0, 3.0),
        x: Vec3::new(s, 0.0, s),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let half = [
        PathSpan::Curve {
            plane: tipped,
            seg: Seg2::Arc {
                center: Vec2::new(0.0, 0.0),
                radius: 7.0,
                start: 0.0,
                sweep: PI,
            },
        },
        PathSpan::Curve {
            plane: tipped,
            seg: Seg2::Line {
                a: Vec2::new(-7.0, 0.0),
                b: Vec2::new(7.0, 0.0),
            },
        },
    ];
    let f = section_frame(&half).unwrap();
    assert!(
        plane_normal(&f).dist(plane_normal(&tipped)) < 1e-12,
        "{f:?}"
    );
    let a = vector_area(&half, tipped.origin).unwrap();
    assert!((a.len() - 24.5 * PI).abs() < 1e-9, "{a:?}");
    // An arc whose centre lies off the axis through `about`, and a full circle: closed form.
    let circle = [PathSpan::Arc {
        a: Vec3::new(5.0, 0.0, 2.0),
        center: Vec3::new(0.0, 0.0, 2.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: TAU,
    }];
    let a = vector_area(&circle, Vec3::new(40.0, -3.0, 9.0)).unwrap();
    assert!(a.dist(Vec3::new(0.0, 0.0, 25.0 * PI)) < 1e-9, "{a:?}");
}

/// A matched piece that runs across two spans (a circle's halves, its seam turned a quarter
/// against the piece's) is cut where it crosses from one to the other, each cut placed on its
/// own span, in the order the piece runs; and a span as Bézier pieces runs through the same
/// points.
#[test]
fn a_piece_across_two_spans_is_cut_at_their_joint() {
    let half = |a: Vec3| PathSpan::Arc {
        a,
        center: Vec3::new(0.0, 0.0, 3.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: PI,
    };
    let frame = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let spans = [
        half(Vec3::new(5.0, 0.0, 3.0)),
        half(Vec3::new(-5.0, 0.0, 3.0)),
    ];
    let sources: Vec<(PathSpan, Seg2)> = spans
        .iter()
        .map(|s| (*s, span_in_frame(s, &frame).unwrap()))
        .collect();
    // From the top of the circle round the left to its bottom.
    let piece = Seg2::Arc {
        center: Vec2::new(0.0, 0.0),
        radius: 5.0,
        start: FRAC_PI_2,
        sweep: PI,
    };
    let parts = span_parts(&sources, &piece, false).unwrap();
    assert_eq!(parts.len(), 2);
    let ends = |p: &PathSpan| (at(p, 0.0), at(p, 1.0));
    let (a0, a1) = ends(&parts[0]);
    let (b0, b1) = ends(&parts[1]);
    assert!(
        a0.dist(Vec3::new(0.0, 5.0, 3.0)) < 1e-9 && a1.dist(Vec3::new(-5.0, 0.0, 3.0)) < 1e-9,
        "{a0:?} {a1:?}"
    );
    assert!(
        b0.dist(Vec3::new(-5.0, 0.0, 3.0)) < 1e-9 && b1.dist(Vec3::new(0.0, -5.0, 3.0)) < 1e-9,
        "{b0:?} {b1:?}"
    );
    // Run the other way: the second span first.
    let back = span_parts(&sources, &piece.reversed(), false).unwrap();
    assert!(
        at(&back[0], 0.0).dist(Vec3::new(0.0, -5.0, 3.0)) < 1e-9,
        "{back:?}"
    );
    assert!(
        at(&back[1], 1.0).dist(Vec3::new(0.0, 5.0, 3.0)) < 1e-9,
        "{back:?}"
    );
    // A piece that is not on the spans in turn.
    let off = Seg2::Arc {
        center: Vec2::new(0.0, 0.0),
        radius: 6.0,
        start: FRAC_PI_2,
        sweep: PI,
    };
    assert!(span_parts(&sources, &off, false).is_none());

    // Both halves, from three quarters of the way round, across the start, to a quarter: the
    // second half first. In the loop's order it is not found; round the loop it is.
    let across = Seg2::Arc {
        center: Vec2::new(0.0, 0.0),
        radius: 5.0,
        start: -FRAC_PI_2,
        sweep: PI,
    };
    assert!(span_parts(&sources, &across, false).is_none());
    let round = span_parts(&sources, &across, true).unwrap();
    assert_eq!(round.len(), 2);
    assert!(
        at(&round[0], 0.0).dist(Vec3::new(0.0, -5.0, 3.0)) < 1e-9,
        "{round:?}"
    );
    assert!(
        at(&round[0], 1.0).dist(Vec3::new(5.0, 0.0, 3.0)) < 1e-9,
        "{round:?}"
    );
    assert!(
        at(&round[1], 1.0).dist(Vec3::new(0.0, 5.0, 3.0)) < 1e-9,
        "{round:?}"
    );
    // Round the loop the other way.
    let back = span_parts(&sources, &across.reversed(), true).unwrap();
    assert!(
        at(&back[0], 0.0).dist(Vec3::new(0.0, 5.0, 3.0)) < 1e-9,
        "{back:?}"
    );
    assert!(
        at(&back[1], 1.0).dist(Vec3::new(0.0, -5.0, 3.0)) < 1e-9,
        "{back:?}"
    );

    let beziers = span_beziers(&parts[0]).unwrap();
    let first = beziers.first().unwrap().point(0.0).unwrap();
    let last = beziers.last().unwrap().point(1.0).unwrap();
    assert!(
        first.dist(a0) < 1e-12 && last.dist(a1) < 1e-9,
        "{first:?} {last:?}"
    );
    for b in &beziers {
        let p = b.point(0.5).unwrap();
        assert!(
            ((p.x * p.x + p.y * p.y).sqrt() - 5.0).abs() < 1e-9 && (p.z - 3.0).abs() < 1e-12,
            "{p:?}"
        );
    }
    let line = span_beziers(&line([0.0, 0.0, 0.0], [3.0, 4.0, 0.0])).unwrap();
    assert_eq!(line.len(), 1);
    assert_eq!(line[0].degree(), 1);
}

/// Parts of one circle or one line are that curve ([`one_curve_runs`]): the two parts a piece of
/// 0° to 180° takes from a circle of radius 5 seamed at 37° (its arc from 217° round to 37°, then
/// its arc from 37°) are one arc from 0° turning π, the arc of the same piece of a circle seamed
/// at 0°. Two lines along one line running on are one line. An arc of another circle, a line that
/// turns, a line running back, and a run of arcs past a whole turn stay apart.
#[test]
fn parts_of_one_circle_or_line_are_that_curve() {
    let c = Vec3::new(0.0, 0.0, 3.0);
    let z = Vec3::new(0.0, 0.0, 1.0);
    let on = |deg: f64| rotate_about(Vec3::new(5.0, 0.0, 3.0), c, z, deg.to_radians());
    let arc = |from: f64, turn: f64| PathSpan::Arc {
        a: on(from),
        center: c,
        axis: z,
        angle: turn.to_radians(),
    };
    let one = one_curve_runs(&[arc(0.0, 37.0), arc(37.0, 143.0)]);
    let [
        PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        },
    ] = one[..]
    else {
        panic!("{one:?}")
    };
    assert!(a.dist(on(0.0)) < 1e-12 && center.dist(c) < 1e-12 && axis.dist(z) < 1e-12);
    assert!((angle - PI).abs() < 1e-12, "{angle}");
    // The same arc turning back about the axis turned over goes on too.
    let back = PathSpan::Arc {
        a: on(37.0),
        center: c,
        axis: z * -1.0,
        angle: (-143f64).to_radians(),
    };
    assert_eq!(one_curve_runs(&[arc(0.0, 37.0), back]).len(), 1);
    // An arc from the same point on a circle of radius 6 (its centre 1 back from the point's
    // radius), or one turning the other way, stays apart.
    let wider = PathSpan::Arc {
        a: on(37.0),
        center: c - (on(37.0) - c) * 0.2,
        axis: z,
        angle: 1.0,
    };
    assert_eq!(one_curve_runs(&[arc(0.0, 37.0), wider]).len(), 2);
    assert_eq!(one_curve_runs(&[arc(37.0, -37.0), arc(0.0, 90.0)]).len(), 2);
    // Arcs past a whole turn stay apart.
    assert_eq!(
        one_curve_runs(&[arc(0.0, 270.0), arc(270.0, 180.0)]).len(),
        2
    );
    // Lines: on along one line, turning, and back.
    let line = |a: [f64; 3], b: [f64; 3]| PathSpan::Line {
        a: Vec3::new(a[0], a[1], a[2]),
        b: Vec3::new(b[0], b[1], b[2]),
    };
    let lines = one_curve_runs(&[
        line([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
        line([2.0, 1.0, 1.0], [6.0, 3.0, 3.0]),
    ]);
    assert!(
        matches!(lines[..], [PathSpan::Line { a, b }] if a.len() < 1e-12 && b.dist(Vec3::new(6.0, 3.0, 3.0)) < 1e-12),
        "{lines:?}"
    );
    assert_eq!(
        one_curve_runs(&[
            line([0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
            line([2.0, 0.0, 0.0], [2.0, 1.0, 0.0])
        ])
        .len(),
        2
    );
    assert_eq!(
        one_curve_runs(&[
            line([0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
            line([2.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        ])
        .len(),
        2
    );
    // Parts that do not meet stay apart.
    assert_eq!(one_curve_runs(&[arc(0.0, 30.0), arc(37.0, 30.0)]).len(), 2);
}

/// A part of no length on a full circle is refused, not read as the whole turn (its ends are
/// equal, as the whole turn's are).
#[test]
fn a_part_of_no_length_on_a_closed_span_is_refused() {
    let circle = PathSpan::Arc {
        a: Vec3::new(5.0, 0.0, 0.0),
        center: Vec3::new(0.0, 0.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: TAU,
    };
    let frame = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let given = span_in_frame(&circle, &frame).unwrap();
    let dot = Seg2::Line {
        a: Vec2::new(5.0, 0.0),
        b: Vec2::new(5.0, 0.0),
    };
    assert!(span_part(&circle, &given, &dot).is_none());
    let whole = span_part(&circle, &given, &given).unwrap();
    assert!(
        matches!(whole, PathSpan::Arc { angle, .. } if (angle - TAU).abs() < 1e-12),
        "{whole:?}"
    );
}

/// How far a loop lies from a plane is the curve's distance, not its control points': a
/// quarter circle as a rational quadratic, its corner control point lifted h = 2e-5 off the
/// plane, rises (√2 − 1)h ≈ 8.28e-6 at its middle, within 1e-5, though the corner is 2e-5 off.
/// A curve whose control points lie in the plane is 0.
#[test]
fn how_far_a_loop_lies_off_a_plane_is_the_curves_not_its_control_points() {
    let h = 2e-5;
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = PathSpan::Bezier(
        SpaceBezier::new(&[
            HPoint::weighted(Vec3::new(5.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(5.0, 5.0, h), w),
            HPoint::weighted(Vec3::new(0.0, 5.0, 0.0), 1.0),
        ])
        .unwrap(),
    );
    let xy = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let rise = (std::f64::consts::SQRT_2 - 1.0) * h;
    let off = farthest_off(&[quarter], &xy, 1e-5).unwrap();
    assert!(
        off >= rise - 1e-15 && off <= rise * 1.002,
        "{off} vs {rise}"
    );
    assert!(off < 1e-5);
    let flat = PathSpan::Arc {
        a: Vec3::new(5.0, 0.0, 0.0),
        center: Vec3::new(0.0, 0.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: TAU,
    };
    // Its rounding only (γ(172) of 5 for the circle's conics), counted.
    let flat_off = farthest_off(&[flat, line([0.0, 0.0, 0.0], [3.0, 4.0, 0.0])], &xy, 1e-5);
    assert!(
        flat_off.is_some_and(|o| (0.0..1e-12).contains(&o)),
        "{flat_off:?}"
    );
}

/// A curve within a hair of the limit is decided by the curve, not its hull (from the review of
/// #33026): a quadratic whose control points rise 0, 1.7499125e-5 and 4.37478125e-6 off the
/// plane rises at most 9.9995e-6 (at t = 4/7), within 1e-5, though its hull halved until it
/// agrees with its ends to a thousandth still reached 1.00056e-5. The same curve 1.0001 times
/// as high rises 1.00005e-5: past.
#[test]
fn a_curve_a_hair_within_the_limit_is_within_it() {
    let rising = |k: f64| {
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(5.0, 0.0, 1.749_912_5e-5 * k), 1.0),
                HPoint::weighted(Vec3::new(10.0, 0.0, 4.374_781_25e-6 * k), 1.0),
            ])
            .unwrap(),
        )
    };
    let top = 9.9995e-6;
    let off = farthest_off(&[rising(1.0)], &xy(), 1e-5).unwrap();
    assert!(off <= 1e-5 && off >= top * (1.0 - 1e-12), "{off}");
    let off = farthest_off(&[rising(1.0001)], &xy(), 1e-5).unwrap();
    assert!(off > 1e-5, "{off}");
}

/// The answer counts its rounding (from the review of #33026): a line from (0, 0, z) to
/// (10, 0, z) has rounding γ(92) · 10 ≈ 1.02e-13 here; at z = 1e-5 − 1e-12, within the limit
/// by more than that, it is within (z plus its rounding), and at z = 1e-5 − 1e-14, within by
/// less, it can't be told from past and counts as past.
#[test]
fn how_far_a_curve_lies_off_counts_its_rounding() {
    let at = |z: f64| farthest_off(&[line([0.0, 0.0, z], [10.0, 0.0, z])], &xy(), 1e-5).unwrap();
    let z = 1e-5 - 1e-12;
    let off = at(z);
    assert!(off <= 1e-5 && off > z && off - z < 2e-13, "{off}");
    let off = at(1e-5 - 1e-14);
    assert!(off > 1e-5, "{off}");
}

/// Nor by how its weights crowd its parameter (from the review of #33026): weights 1, 1e-30,
/// 1e-60 and control points rising 0, 1.5e-5 and 0 are, in standard form (middle weight
/// 1e-30 / √1e-60 = 1), the parabola that rises 1.5e-5 / 2 = 7.5e-6 at its middle: within
/// 1e-5, where its own halves' hulls stayed near 1.5e-5.
#[test]
fn a_curve_is_within_the_limit_however_its_weights_crowd_it() {
    let span = PathSpan::Bezier(
        SpaceBezier::new(&[
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(5.0, 0.0, 1.5e-5), 1e-30),
            HPoint::weighted(Vec3::new(10.0, 0.0, 0.0), 1e-60),
        ])
        .unwrap(),
    );
    let off = farthest_off(&[span], &xy(), 1e-5).unwrap();
    assert!((7.5e-6 * (1.0 - 1e-12)..=1e-5).contains(&off), "{off}");
}

/// The area a section encloses does not hang on how its spans are weighted: a 10 × 10 square of
/// four rational lines, each with end weights 1 and 1e20 (the same straight edges), encloses
/// 100, as the square of plain lines does, and has its frame.
#[test]
fn a_sections_area_does_not_hang_on_its_spans_weights() {
    let corners = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(0.0, 10.0, 0.0),
    ];
    let square: Vec<PathSpan> = (0..4)
        .map(|k| {
            PathSpan::Bezier(
                SpaceBezier::new(&[
                    HPoint::weighted(corners[k], 1.0),
                    HPoint::weighted(corners[(k + 1) % 4], 1e20),
                ])
                .unwrap(),
            )
        })
        .collect();
    let area = vector_area(&square, Vec3::new(5.0, 5.0, 0.0)).unwrap();
    assert!(area.dist(Vec3::new(0.0, 0.0, 100.0)) < 1e-9, "{area:?}");
    let frame = section_frame(&square).unwrap();
    assert!(plane_normal(&frame).dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-12);
}

/// Nor on how far a conic's middle weight is from one (from the review of #33009): two rational
/// quadratics (0,0) (5,5) (10,0) and back by (5,−5), each with weights 1, 1e20, 1, are their
/// control polygons to rounding, so the loop encloses 50 and has its frame (Gauss–Legendre
/// measured about 6e-16). With middle weights 1e-20 each arc is its chord: no area, no frame.
/// Against closed forms and measures of its own: a 150° circular arc of radius 10 (w = cos 75°,
/// an ellipse's share) closed by its chord encloses the circle's segment 100 (h − sin h cos h);
/// hyperbolic arcs (w = 2.5 and 50) enclose what a polygon of 20000 of their points does.
#[test]
fn a_sections_area_does_not_hang_on_a_conics_middle_weight() {
    let conic = |a: Vec3, m: Vec3, b: Vec3, w: f64| {
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(a, 1.0),
                HPoint::weighted(m, w),
                HPoint::weighted(b, 1.0),
            ])
            .unwrap(),
        )
    };
    let about = Vec3::new(5.0, 0.0, 0.0);
    let (o, top, right, bottom) = (
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(5.0, 5.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(5.0, -5.0, 0.0),
    );
    let lens = |w: f64| [conic(o, top, right, w), conic(right, bottom, o, w)];
    let area = vector_area(&lens(1e20), about).unwrap();
    assert!(area.dist(Vec3::new(0.0, 0.0, -50.0)) < 1e-9, "{area:?}");
    assert!(section_frame(&lens(1e20)).is_some());
    let area = vector_area(&lens(1e-20), about).unwrap();
    assert!(area.len() < 1e-12, "{area:?}");
    assert!(section_frame(&lens(1e-20)).is_none());
    // a 150° arc of radius 10 about the origin, from −75° to 75°, and its chord
    let h = 5.0 * PI / 12.0;
    let (sin, cos) = crate::det::sin_cos(h);
    let (from, to) = (
        Vec3::new(10.0 * cos, -10.0 * sin, 0.0),
        Vec3::new(10.0 * cos, 10.0 * sin, 0.0),
    );
    let segment = [
        conic(from, Vec3::new(10.0 / cos, 0.0, 0.0), to, cos),
        PathSpan::Line { a: to, b: from },
    ];
    let area = vector_area(&segment, Vec3::ZERO).unwrap();
    assert!((area.z - 100.0 * (h - sin * cos)).abs() < 1e-9, "{area:?}");
    // hyperbolic arcs and their chords, against a fine polygon of their points
    for w in [2.5, 50.0] {
        let arc = conic(o, top, right, w);
        let n = 20_000;
        let pts: Vec<Vec3> = (0..=n)
            .map(|i| at(&arc, f64::from(i) / f64::from(n)))
            .collect();
        let polygon = pts.windows(2).fold(Vec3::ZERO, |sum, p| {
            sum + (p[0] - about).cross(p[1] - about) * 0.5
        }) + (right - about).cross(o - about) * 0.5;
        let closed = vector_area(&[arc, PathSpan::Line { a: right, b: o }], about).unwrap();
        assert!(
            closed.dist(polygon) < 1e-6 * polygon.len(),
            "{w}: {closed:?} {polygon:?}"
        );
    }
}

/// Gauss–Legendre, which takes a conic whose middle weight is in [½, 2], is exact to rounding
/// there (from the review of #33009): a quarter circle of radius 10 (w = cos 45°) closed by its
/// chord encloses 100 (π/4 − ½), and the hyperbolic arc (0,0) (5,5) (10,0) with w = 2 closed by
/// its chord encloses its share s = r (r − acosh 2 / 3), r = 2/√3, of the control triangle's 25
/// (the closed form the code takes outside [½, 2]), each to 1e-13.
#[test]
fn a_conics_area_is_exact_to_rounding_for_every_middle_weight() {
    let conic = |a: Vec3, m: Vec3, b: Vec3, w: f64| {
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(a, 1.0),
                HPoint::weighted(m, w),
                HPoint::weighted(b, 1.0),
            ])
            .unwrap(),
        )
    };
    let (from, corner, to) = (
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(0.0, 10.0, 0.0),
    );
    let quarter = [
        conic(from, corner, to, crate::det::sqrt(0.5)),
        PathSpan::Line { a: to, b: from },
    ];
    let area = vector_area(&quarter, Vec3::ZERO).unwrap();
    let segment = 100.0 * (PI / 4.0 - 0.5);
    assert!(
        (area.z - segment).abs() < 1e-13 * 100.0,
        "{area:?} {segment}"
    );
    let (o, top, right) = (
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(5.0, 5.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
    );
    let hyperbola = [conic(o, top, right, 2.0), PathSpan::Line { a: right, b: o }];
    let area = vector_area(&hyperbola, Vec3::new(5.0, 0.0, 0.0)).unwrap();
    let r = 2.0 / crate::det::sqrt(3.0);
    let share = r * (r - crate::det::acosh(2.0) / 3.0);
    assert!(
        (area.z + 25.0 * share).abs() < 1e-13 * 25.0,
        "{area:?} {share}"
    );
}

/// Whether a section encloses an area is decided past a proved bound on its rounding (from the
/// review of #33009). An arc of radius 1e3 through 1e-2 rad (a chord of 10) closed by its chord
/// encloses its segment R² (θ − sin θ) / 2 ≈ R² θ³ / 12 = 0.0833, far past the bound (about
/// 3.4e-7 here), and has its frame, square to the arc's axis; the arc and then the same arc back
/// in two halves encloses none, whatever its rounding leaves.
#[test]
fn whether_a_section_encloses_an_area_is_decided_past_its_rounding() {
    let (radius, angle) = (1e3, 1e-2);
    let center = Vec3::new(0.0, -radius, 0.0);
    let a = Vec3::ZERO;
    let end = rotate_about(a, center, Vec3::Z, angle);
    let arc = PathSpan::Arc {
        a,
        center,
        axis: Vec3::Z,
        angle,
    };
    let segment = [arc, PathSpan::Line { a: end, b: a }];
    let area = vector_area(&segment, Vec3::ZERO).unwrap();
    let expected = radius * radius * angle * angle * angle / 12.0;
    assert!(
        (area.z - expected).abs() < 1e-3 * expected,
        "{area:?} {expected}"
    );
    let frame = section_frame(&segment).unwrap();
    assert!(plane_normal(&frame).dist(Vec3::Z) < 1e-9);
    let middle = rotate_about(a, center, Vec3::Z, angle / 2.0);
    let there_and_back = [
        arc,
        PathSpan::Arc {
            a: end,
            center,
            axis: Vec3::Z,
            angle: -angle / 2.0,
        },
        PathSpan::Arc {
            a: middle,
            center,
            axis: Vec3::Z,
            angle: -angle / 2.0,
        },
    ];
    assert!(section_frame(&there_and_back).is_none());
}

/// The bound holds for the loft's most pieces, 4096, and is what decides (from the review of
/// #33009). A quarter annulus between radii 10 and 10 − δ about the origin, each rim in 2048
/// arcs and closed by two radial lines, encloses π/4 (100 − (10 − δ)²) = π/4 (20 δ − δ²). Its
/// bound about the centre, f0 = 2 γ(4098+256) Σ M with M = 3 r (|c − o| + r) + r² θ, is about
/// 1.2e-6; about the centroid the frame takes (|c − o| ≤ 9) it is at most 1.9 f0. So with δ
/// for 4 f0 of area it has its frame and with δ for f0 / 4 it has none, whatever the rounding
/// (far smaller) left. And the bound is the section's own size's: a circle of radius 10 in
/// 4096 arcs about (1e6, −2e6, 3e5) encloses 100π, within 1e-8 of it, with a bound under 1e-8
/// of it, and has its frame.
#[test]
fn a_section_of_4096_pieces_is_decided_by_its_bound() {
    let quarter = |delta: f64| {
        let (n, h) = (2048_u32, FRAC_PI_2 / 2048.0);
        let at = |r: f64, k: u32| {
            let (sin, cos) = crate::det::sin_cos(h * f64::from(k));
            Vec3::new(r * cos, r * sin, 0.0)
        };
        let inner = 10.0 - delta;
        let mut spans: Vec<PathSpan> = (0..n)
            .map(|k| PathSpan::Arc {
                a: at(10.0, k),
                center: Vec3::ZERO,
                axis: Vec3::Z,
                angle: h,
            })
            .collect();
        spans.push(PathSpan::Line {
            a: at(10.0, n),
            b: at(inner, n),
        });
        spans.extend((0..n).map(|k| PathSpan::Arc {
            a: at(inner, n - k),
            center: Vec3::ZERO,
            axis: Vec3::Z * -1.0,
            angle: h,
        }));
        spans.push(PathSpan::Line {
            a: at(inner, 0),
            b: at(10.0, 0),
        });
        spans
    };
    let (_, f0) = vector_area_and_rounding(&quarter(1e-3), Vec3::ZERO).unwrap();
    assert!(f0 > 1e-6 && f0 < 1.5e-6, "{f0}");
    let enclosing = |area: f64| area / (5.0 * PI);
    let above = quarter(enclosing(4.0 * f0));
    let area = vector_area(&above, Vec3::ZERO).unwrap();
    assert!((area.z - 4.0 * f0).abs() < 0.05 * f0, "{area:?} {f0}");
    let frame = section_frame(&above).unwrap();
    assert!(plane_normal(&frame).dist(Vec3::Z) < 1e-6, "{frame:?}");
    assert!(section_frame(&quarter(enclosing(f0 / 4.0))).is_none());
    // far from the origin
    let center = Vec3::new(1e6, -2e6, 3e5);
    let h = TAU / 4096.0;
    let circle: Vec<PathSpan> = (0..4096_u32)
        .map(|k| {
            let (sin, cos) = crate::det::sin_cos(h * f64::from(k));
            PathSpan::Arc {
                a: center + Vec3::new(10.0 * cos, 10.0 * sin, 0.0),
                center,
                axis: Vec3::Z,
                angle: h,
            }
        })
        .collect();
    let (area, bound) = vector_area_and_rounding(&circle, center).unwrap();
    assert!((area.z - 100.0 * PI).abs() < 1e-8 * 100.0 * PI, "{area:?}");
    assert!(bound < 1e-8 * 100.0 * PI, "{bound}");
    let frame = section_frame(&circle).unwrap();
    assert!(plane_normal(&frame).dist(Vec3::Z) < 1e-9);
}

/// A span's projection collapses only when bounds or its length say so (from the review of
/// #33009): the lens of two conics (0,0) (5,5) (10,0) and back by (5,−5), weights 1, 1e20, 1,
/// is framed with both conics, their ends 10 apart (a quadrature of such a conic sees only its
/// apex). One closed cubic, (0,0) (30,0) (0,30) back to (0,0), is framed too, its ends one point
/// and its middle 11.25·√2 = 15.9 away (the cubic at ½ is (11.25, 11.25)). A line of 1e-7 between
/// them collapses: `Square` names it.
#[test]
fn a_span_collapses_only_where_its_bounds_or_length_say_so() {
    let conic = |a: Vec3, m: Vec3, b: Vec3, w: f64| {
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(a, 1.0),
                HPoint::weighted(m, w),
                HPoint::weighted(b, 1.0),
            ])
            .unwrap(),
        )
    };
    let (o, top, right, bottom) = (
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(5.0, 5.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(5.0, -5.0, 0.0),
    );
    let lens = [conic(o, top, right, 1e20), conic(right, bottom, o, 1e20)];
    let framed = frame_section(&lens).unwrap();
    assert_eq!(framed.segs.len(), 2);
    let cubic = |pts: [Vec3; 4]| {
        PathSpan::Bezier(SpaceBezier::new(&pts.map(|p| HPoint::weighted(p, 1.0))).unwrap())
    };
    let loop_ = [cubic([
        o,
        Vec3::new(30.0, 0.0, 0.0),
        Vec3::new(0.0, 30.0, 0.0),
        o,
    ])];
    let framed = frame_section(&loop_).unwrap();
    assert_eq!(framed.segs.len(), 1);
    assert!((at(&loop_[0], 0.5).dist(o) - 11.25 * crate::det::sqrt(2.0)).abs() < 1e-12);
    let tiny = Vec3::new(1e-7, 0.0, 0.0);
    let with_tiny = [
        conic(o, top, right, 1.0),
        line([10.0, 0.0, 0.0], [10.0 - 1e-7, 0.0, 0.0]),
        conic(right - tiny, bottom, o, 1.0),
    ];
    assert_eq!(
        frame_section(&with_tiny).err(),
        Some(FrameRefusal::Square(1))
    );
}

/// A span the matched piece only touches gives no part (from the review of #33009): lines on x
/// from −10000 to 0 and from 0 to 10000, and the piece the second line, cut at 0, 0 and 1, give
/// that line alone.
#[test]
fn a_span_a_piece_only_touches_gives_no_part() {
    let spans = [
        line([-10_000.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        line([0.0, 0.0, 0.0], [10_000.0, 0.0, 0.0]),
    ];
    let sources: Vec<(PathSpan, Seg2)> = spans
        .iter()
        .map(|s| (*s, span_in_frame(s, &xy()).unwrap()))
        .collect();
    let piece = Seg2::Line {
        a: Vec2::new(0.0, 0.0),
        b: Vec2::new(10_000.0, 0.0),
    };
    let parts = span_parts(&sources, &piece, false).unwrap();
    assert_eq!(parts.len(), 1);
    assert!(at(&parts[0], 0.0).dist(Vec3::ZERO) < 1e-9);
    assert!(at(&parts[0], 1.0).dist(Vec3::new(10_000.0, 0.0, 0.0)) < 1e-9);
}

/// A rational quadratic's weights scaled together are the same conic, at any scale (from the
/// review of #33009): weights 1e200, 5e199, 1e200 and 1e-200, 5e-201, 1e-200 frame as 1, ½, 1
/// do, to the same plane segment. And unequal end weights 1e300, 1e-300 with middle weight
/// 1e-300 are the conic of middle weight 1e-300 / √(1e300 · 1e-300) = 1e-300 (taken from the
/// review of #33026; w1 / √w0 alone underflows to zero), which frames as that conic does.
#[test]
fn a_conics_weights_scaled_together_are_the_same_conic() {
    let conic = |s: f64| {
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), s),
                HPoint::weighted(Vec3::new(5.0, 5.0, 0.0), 0.5 * s),
                HPoint::weighted(Vec3::new(10.0, 0.0, 0.0), s),
            ])
            .unwrap(),
        )
    };
    let one = frame_spans(&[conic(1.0)], &xy()).unwrap();
    let uneven = |w: [f64; 3]| {
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), w[0]),
                HPoint::weighted(Vec3::new(5.0, 5.0, 0.0), w[1]),
                HPoint::weighted(Vec3::new(10.0, 0.0, 0.0), w[2]),
            ])
            .unwrap(),
        )
    };
    let crowded = frame_spans(&[uneven([1e300, 1e-300, 1e-300])], &xy()).unwrap();
    let plain = frame_spans(&[uneven([1.0, 1e-300, 1.0])], &xy()).unwrap();
    assert_eq!(crowded.len(), plain.len());
    for (a, b) in crowded.iter().zip(&plain) {
        let (sa, sb) = (
            span_in_frame(a, &xy()).unwrap(),
            span_in_frame(b, &xy()).unwrap(),
        );
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            assert!(sa.point_at(t).dist(sb.point_at(t)) < 1e-12, "{sa:?} {sb:?}");
        }
    }
    for s in [1e200, 1e-200] {
        let scaled = frame_spans(&[conic(s)], &xy()).unwrap();
        assert_eq!(scaled.len(), one.len());
        for (a, b) in scaled.iter().zip(&one) {
            let (sa, sb) = (
                span_in_frame(a, &xy()).unwrap(),
                span_in_frame(b, &xy()).unwrap(),
            );
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                assert!(
                    sa.point_at(t).dist(sb.point_at(t)) < 1e-12,
                    "{s}: {sa:?} {sb:?}"
                );
            }
        }
    }
}

/// A rational span of degree three or more is told by its kind, before its area is asked: a
/// cubic with weights 1, 2, 2, 1 closing a 10 × 10 corner is refused as `Rational` (not as no
/// area, though its area has no rounding bound), while a conic of weight 2 and a polynomial
/// cubic are not rational spans in this sense.
#[test]
fn a_rational_cubic_is_told_by_its_kind() {
    let cubic = |w: [f64; 4]| {
        let pts = [
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(5.0, 10.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
        ];
        PathSpan::Bezier(
            SpaceBezier::new(&[
                HPoint::weighted(pts[0], w[0]),
                HPoint::weighted(pts[1], w[1]),
                HPoint::weighted(pts[2], w[2]),
                HPoint::weighted(pts[3], w[3]),
            ])
            .unwrap(),
        )
    };
    let closing = |c: PathSpan| {
        [
            line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            c,
            line([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]),
        ]
    };
    let rational = closing(cubic([1.0, 2.0, 2.0, 1.0]));
    assert!(has_rational(&rational));
    assert_eq!(frame_section(&rational).err(), Some(FrameRefusal::Rational));
    let plain = closing(cubic([1.0; 4]));
    assert!(!has_rational(&plain));
    assert!(frame_section(&plain).is_ok());
    let conic = PathSpan::Bezier(
        SpaceBezier::new(&[
            HPoint::weighted(Vec3::new(10.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(10.0, 10.0, 0.0), 2.0),
            HPoint::weighted(Vec3::new(0.0, 10.0, 0.0), 1.0),
        ])
        .unwrap(),
    );
    assert!(!has_rational(&closing(conic)));
}

fn xy() -> Plane {
    Plane {
        origin: Vec3::ZERO,
        x: Vec3::X,
        y: Vec3::Y,
    }
}

/// A cubic closed at a corner, (0,0) (3,4) (−3,4) (0,0) in the frame, run backwards is its part
/// backwards: at its seam its two ends leave different ways, so each end of the part is compared
/// with the side of the seam it leaves or reaches (from the review of #33026). Run forwards it is
/// itself.
#[test]
fn a_cubic_closed_at_a_corner_runs_the_way_its_part_does() {
    let span = PathSpan::Bezier(
        SpaceBezier::cubic([
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 4.0, 1.0),
            Vec3::new(-3.0, 4.0, 1.0),
            Vec3::new(0.0, 0.0, 0.0),
        ])
        .unwrap(),
    );
    let given = span_in_frame(&span, &xy()).unwrap();
    let forward = span_part(&span, &given, &given).unwrap();
    let back = span_part(&span, &given, &given.reversed()).unwrap();
    for t in [0.25, 0.5, 0.75] {
        assert!(
            at(&forward, t).dist(at(&span, t)) < 1e-9,
            "forward at {t}: {forward:?}"
        );
        assert!(
            at(&back, t).dist(at(&span, 1.0 - t)) < 1e-9,
            "back at {t}: {back:?}"
        );
    }
}

/// A whole turn that sets off inside a span comes round to it again (from the review of #33026): the
/// circle of radius 5 as two half circles, from the top of the first round to the top again, is
/// the first's tail, the whole second, and the first's head; the other way round, the same
/// three backwards.
#[test]
fn a_whole_turn_from_inside_a_span_comes_round_to_it_again() {
    let half = |a: Vec3| PathSpan::Arc {
        a,
        center: Vec3::ZERO,
        axis: Vec3::Z,
        angle: PI,
    };
    let sources: Vec<(PathSpan, Seg2)> = [
        half(Vec3::new(5.0, 0.0, 0.0)),
        half(Vec3::new(-5.0, 0.0, 0.0)),
    ]
    .iter()
    .map(|s| (*s, span_in_frame(s, &xy()).unwrap()))
    .collect();
    let whole = Seg2::Arc {
        center: Vec2::ZERO,
        radius: 5.0,
        start: FRAC_PI_2,
        sweep: TAU,
    };
    let (top, left, right) = (
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(-5.0, 0.0, 0.0),
        Vec3::new(5.0, 0.0, 0.0),
    );
    for (what, piece, ends) in [
        ("round", whole, [(top, left), (left, right), (right, top)]),
        (
            "back",
            whole.reversed(),
            [(top, right), (right, left), (left, top)],
        ),
    ] {
        let parts = span_parts(&sources, &piece, true).unwrap();
        assert_eq!(parts.len(), 3, "{what}: {parts:?}");
        for (p, (a, b)) in parts.iter().zip(ends) {
            assert!(
                at(p, 0.0).dist(a) < 1e-9 && at(p, 1.0).dist(b) < 1e-9,
                "{what}: {p:?}"
            );
            assert!((at(p, 0.5).length() - 5.0).abs() < 1e-9, "{what}: {p:?}");
        }
    }
}

/// A conic's part is in standard form, its parameter not a linear one of the conic's, so a point
/// found on an eighth of it is placed back on the conic through that form (from the review of
/// #33026). The conic (0,0,0) (10,0,4) (−1,0,8), weights 1, 2, 1, projects onto the frame's x
/// axis out to x ≈ 6.5 and back: x = 1 at t ≈ 0.027 going out and t ≈ 0.947 coming back. The
/// piece from x = 1 to x = −1 is the coming back one, from z ≈ 7.2534 to the end.
#[test]
fn a_part_on_a_conics_returning_branch_is_found() {
    let span = PathSpan::Bezier(
        SpaceBezier::new(&[
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(10.0, 0.0, 4.0), 2.0),
            HPoint::weighted(Vec3::new(-1.0, 0.0, 8.0), 1.0),
        ])
        .unwrap(),
    );
    let given = span_in_frame(&span, &xy()).unwrap();
    assert!(matches!(given, Seg2::Conic { .. }), "{given:?}");
    let back = Seg2::Line {
        a: Vec2::new(1.0, 0.0),
        b: Vec2::new(-1.0, 0.0),
    };
    let got = span_part(&span, &given, &back).unwrap();
    assert!(
        at(&got, 0.0).dist(Vec3::new(1.0, 0.0, 7.253_438_067_856_478)) < 1e-6,
        "{got:?}"
    );
    assert!(
        at(&got, 1.0).dist(Vec3::new(-1.0, 0.0, 8.0)) < 1e-9,
        "{got:?}"
    );
}

/// An arc may turn either way: −2π about z is 2π about −z, as Bézier spans too, and frames as a
/// section; a quarter turn back ends a quarter turn back (from the review of #33026).
#[test]
fn an_arc_turning_back_is_the_arc_about_its_axis_turned_over() {
    let a = Vec3::new(5.0, 0.0, 0.0);
    let back = PathSpan::Arc {
        a,
        center: Vec3::ZERO,
        axis: Vec3::Z,
        angle: -TAU,
    };
    let over = PathSpan::Arc {
        a,
        center: Vec3::ZERO,
        axis: Vec3::Z * -1.0,
        angle: TAU,
    };
    let (b, o) = (span_beziers(&back).unwrap(), span_beziers(&over).unwrap());
    assert_eq!(b.len(), o.len());
    for (x, y) in b.iter().zip(&o) {
        for t in [0.0, 0.3, 0.5, 1.0] {
            assert!(x.point(t).unwrap().dist(y.point(t).unwrap()) < 1e-12);
        }
    }
    let frame = section_frame(&[back]).unwrap();
    assert!(
        plane_normal(&frame).dist(Vec3::Z * -1.0) < 1e-12,
        "{frame:?}"
    );
    let quarter = PathSpan::Arc {
        a,
        center: Vec3::ZERO,
        axis: Vec3::Z,
        angle: -FRAC_PI_2,
    };
    let q = span_beziers(&quarter).unwrap();
    assert!(
        q.last()
            .unwrap()
            .point(1.0)
            .unwrap()
            .dist(Vec3::new(0.0, -5.0, 0.0))
            < 1e-12
    );
}

/// A curve known only as points stands for its chords where its points lie on one line (#32026):
/// a straight run of points and a two-point line do; a bent run, points all in one place, a
/// point that is not a number, and no points do not.
#[test]
fn points_lie_on_one_line_only_where_their_chords_are_it() {
    let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    assert!(points_on_one_line(&[
        p(0.0, 0.0, 0.0),
        p(1.0, 1.0, 1.0),
        p(2.0, 2.0, 2.0),
        p(5.0, 5.0, 5.0)
    ]));
    assert!(points_on_one_line(&[p(0.0, 0.0, 0.0), p(3.0, 4.0, 0.0)]));
    assert!(!points_on_one_line(&[
        p(0.0, 0.0, 0.0),
        p(1.0, 0.1, 0.0),
        p(2.0, 0.0, 0.0)
    ]));
    assert!(!points_on_one_line(&[p(1.0, 1.0, 1.0), p(1.0, 1.0, 1.0)]));
    assert!(!points_on_one_line(&[
        p(0.0, 0.0, 0.0),
        p(f64::NAN, 0.0, 0.0),
        p(2.0, 0.0, 0.0)
    ]));
    assert!(!points_on_one_line(&[]));
}

/// A rational curve's control points moved square onto a plane make its projection: a quarter
/// circle's conic (weights 1, s, 1 with s = √½) tilted off the plane z = 2 comes down to it with x
/// and y as they were, at the control points and between them; one in the plane stays bit for bit.
#[test]
fn control_points_move_square_onto_a_plane() {
    let plane = Plane {
        origin: Vec3::new(7.0, -3.0, 2.0),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::new(1.0, 0.0, 0.0),
    };
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let conic = |z: [f64; 3]| {
        [
            [1.0, 0.0, z[0], 1.0],
            [s, s, z[1] * s, s],
            [0.0, 1.0, z[2], 1.0],
        ]
    };
    let mut tilted = conic([2.5, 1.0, 1.75]);
    onto_plane(&mut tilted, &plane);
    for (a, b) in tilted
        .iter()
        .flatten()
        .zip(conic([2.0; 3]).iter().flatten())
    {
        assert!((a - b).abs() < 1e-15, "{tilted:?}");
    }
    let mut level = conic([2.0; 3]);
    onto_plane(&mut level, &plane);
    assert_eq!(level, conic([2.0; 3]));
}

/// Closing a joint by moving a short line's start onto its end leaves it no length, and that is
/// found (from the review of #33026): a line 1e-5 long that starts 1e-5 past where the line before it
/// ends is drawn back to nothing; one 1e-3 long keeps its length.
#[test]
fn a_short_line_a_joint_draws_to_nothing_is_found() {
    let ring = |left: f64| {
        let end = Vec2::new(10.0 - left, 0.0);
        vec![
            Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: end,
            },
            Seg2::Line {
                a: end + Vec2::new(1e-5, 0.0),
                b: Vec2::new(10.0, 0.0),
            },
            Seg2::Line {
                a: Vec2::new(10.0, 0.0),
                b: Vec2::new(10.0, 10.0),
            },
            Seg2::Line {
                a: Vec2::new(10.0, 10.0),
                b: Vec2::new(0.0, 0.0),
            },
        ]
    };
    let mut gone = ring(0.0);
    assert_eq!(short_segment(&gone), None);
    assert!(close_joints(&mut gone, 2e-5));
    assert_eq!(short_segment(&gone), Some(1));
    let mut kept = ring(1e-3);
    assert!(close_joints(&mut kept, 2e-5));
    assert_eq!(short_segment(&kept), None);
}

/// [`loops_inside`], never stopped.
fn inside(outline: &[Vec3], curves: &[Vec<Vec3>], join: f64) -> Vec<usize> {
    loops_inside(outline, curves, join, join, &|| false).unwrap()
}

/// The outline of a square of side 20 with its corners 2 up and 2 down, and beside it what a
/// sketch may hold: two half circles that make a ring inside it, a triangle of three lines drawn
/// in no order, a line across it, a ring beside it, a smaller square 30 above it and three lines
/// from one point. The ring, the triangle and the square above are the loops inside it, also when
/// the outline is raised at one corner only, seen from below, and turned far from the origin.
///
/// A line from a corner of the triangle that ends loose inside it or out is no part of it, and the
/// triangle is a loop still, whichever of them comes first; so is a closed curve with a line from
/// its end. Two triangles that share a corner, or a side, are one thing in the outline.
#[test]
fn the_loops_inside_a_bent_outline_are_told_from_what_else_a_sketch_holds() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let half = |cx: f64, from: f64| -> Vec<Vec3> {
        (0..=16)
            .map(|k| from + PI * f64::from(k) / 16.0)
            .map(|a| rotate_about(v(3.0, 0.0, 0.0), Vec3::ZERO, v(0.0, 0.0, 1.0), a))
            .map(|p| p + v(cx, 0.0, 0.0))
            .collect()
    };
    let square = |s: f64, z: f64, up: [f64; 4]| -> Vec<Vec3> {
        let corners = [(-s, -s), (s, -s), (s, s), (-s, s)];
        corners
            .iter()
            .zip(up)
            .map(|((x, y), u)| v(*x, *y, z + u))
            .collect()
    };
    let mut above = square(8.0, 30.0, [0.0; 4]);
    above.extend(above.first().copied());
    let (a, b, c) = (v(5.0, 5.0, 0.0), v(8.0, 5.0, 0.0), v(5.0, 8.0, 0.0));
    let o = v(-6.0, -6.0, 0.0);
    let curves = vec![
        half(0.0, 0.0),
        vec![a, b],
        vec![v(-9.0, -5.0, 0.0), v(9.0, -5.0, 0.0)],
        half(0.0, PI),
        vec![c, a],
        half(40.0, 0.0),
        half(40.0, PI),
        above,
        vec![b, c],
        vec![o, o + v(1.0, 0.0, 0.0)],
        vec![o, o + v(0.0, 1.0, 0.0)],
        vec![o, o + v(-1.0, 0.0, 0.0)],
    ];
    let want = vec![0, 1, 3, 4, 7, 8];
    for up in [[2.0, -2.0, 2.0, -2.0], [0.0, 0.0, 0.5, 0.0]] {
        let outline = square(10.0, 0.0, up);
        assert_eq!(inside(&outline, &curves, 1e-3), want, "{up:?}");
        let back: Vec<Vec3> = outline.iter().rev().copied().collect();
        assert_eq!(inside(&back, &curves, 1e-3), want, "{up:?} back");
        let axis = v(1.0, 2.0, 3.0) * (1.0 / 14.0_f64.sqrt());
        let moved = |p: &Vec3| rotate_about(*p, Vec3::ZERO, axis, 1.1) + v(5e3, -2e3, 7e3);
        let outline: Vec<Vec3> = outline.iter().map(moved).collect();
        let curves: Vec<Vec<Vec3>> = curves
            .iter()
            .map(|c| c.iter().map(moved).collect())
            .collect();
        assert_eq!(inside(&outline, &curves, 1e-3), want, "{up:?} moved");
    }
    assert!(inside(&[a, b], &curves, 1e-3).is_empty());

    let outline = square(10.0, 0.0, [2.0, -2.0, 2.0, -2.0]);
    let triangle = [vec![a, b], vec![b, c], vec![c, a]];
    let far = v(5.0, 5.0, 0.0) + v(-2.0, -2.0, 0.0);
    let ring: Vec<Vec3> = half(0.0, 0.0).into_iter().chain(half(0.0, PI)).collect();
    let on_ring = v(3.0, 0.0, 0.0);
    let closed = |curves: Vec<Vec<Vec3>>| inside(&outline, &curves, 1e-3);
    for turn in 0..3 {
        let mut curves = triangle.to_vec();
        curves.rotate_left(turn);
        assert_eq!(closed(curves.clone()), [0, 1, 2], "{turn}");
        curves.push(vec![a, far]);
        curves.push(vec![far, v(-20.0, 0.0, 0.0)]);
        assert_eq!(closed(curves.clone()), [0, 1, 2], "{turn}: tail last");
        curves.rotate_right(2);
        assert_eq!(closed(curves), [2, 3, 4], "{turn}: tail first");
    }
    assert_eq!(closed(vec![ring.clone()]), [0]);
    assert_eq!(closed(vec![vec![v(0.0, 0.0, 0.0), on_ring], ring]), [1]);
    let d = v(8.0, 8.0, 0.0);
    let beside = [vec![b, d], vec![d, c]];
    assert_eq!(closed([&triangle[..], &beside].concat()), [0, 1, 2, 3, 4]);
    let corner = [
        vec![a, far],
        vec![far, v(5.0, 3.0, 0.0)],
        vec![v(5.0, 3.0, 0.0), a],
    ];
    assert_eq!(
        closed([&triangle[..], &corner].concat()),
        [0, 1, 2, 3, 4, 5]
    );

    // A line from the triangle to another one outside, and a loop outside along one of its sides.
    let out = [v(15.0, 5.0, 0.0), v(20.0, 5.0, 0.0), v(15.0, 9.0, 0.0)];
    let bridged = [
        vec![b, out[0]],
        vec![out[0], out[1]],
        vec![out[1], out[2]],
        vec![out[2], out[0]],
    ];
    let along = [vec![b, out[1]], vec![out[1], c]];
    for beside in [&bridged[..], &along] {
        let mut curves = [&triangle[..], beside].concat();
        assert_eq!(closed(curves.clone()), [0, 1, 2]);
        curves.rotate_right(beside.len());
        let first = beside.len();
        assert_eq!(closed(curves), [first, first + 1, first + 2]);
    }
}

/// A 20 × 20 loop with one corner 2 higher, 40 over (or under) flat rings that lie within the
/// upright walls through it: they are inside. The loop's mean plane leans by 2/40 along x and
/// along y, so square to it the loop is seen 2 to the side of the rings: the 18 × 18 one sticks out
/// there, and is found square to its own plane. A copy of the loop as far away, the 20 × 20 square
/// over the flat loop, and one 22 wide are other outlines, not holes.
#[test]
fn a_loop_moved_off_its_holes_still_has_them_inside() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let square = |s: f64, z: f64, lift: f64| -> Vec<Vec3> {
        let corners = [(-s, -s, 0.0), (s, -s, 0.0), (s, s, lift), (-s, s, 0.0)];
        corners.map(|(x, y, up)| v(x, y, z + up)).to_vec()
    };
    let sides = |p: &[Vec3]| -> Vec<Vec<Vec3>> {
        let next = p.iter().cycle().skip(1);
        p.iter().zip(next).map(|(a, b)| vec![*a, *b]).collect()
    };
    for far in [40.0, -40.0] {
        let bent = square(10.0, far, 2.0);
        for half in [3.0, 9.0] {
            let ring = square(half, 0.0, 0.0);
            assert_eq!(
                inside(&bent, &sides(&ring), 1e-3),
                [0, 1, 2, 3],
                "{half} wide, {far} off"
            );
            let mut whole = ring.clone();
            whole.extend(ring.first().copied());
            assert_eq!(inside(&bent, &[whole], 1e-3), [0], "{half}, one curve");
        }
        let copy = sides(&square(10.0, 0.0, 2.0));
        assert!(inside(&bent, &copy, 1e-3).is_empty(), "{far}: a copy");
        let flat = square(10.0, far, 0.0);
        for other in [10.0, 11.0] {
            let other = sides(&square(other, 0.0, 0.0));
            assert!(inside(&flat, &other, 1e-3).is_empty(), "{far}");
            assert!(inside(&bent, &other, 1e-3).is_empty(), "{far}: bent");
        }
    }
}

/// A ring of radius 1 that stands upright in the plane y = ±100, at x = −8, far beside a 20 × 20
/// loop with its corners 2 up and down in turn, is no hole of it, though the loop seen along y has
/// an area with the ring in it. A flat ring 200 under a loop that leans by atan √2, 54.7°, is one.
#[test]
fn a_ring_upright_beside_a_loop_is_not_inside_it() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let ring = |centre: Vec3, axis: Vec3, from: Vec3| -> Vec<Vec3> {
        (0..=32)
            .map(|k| PI * f64::from(k % 32) / 16.0)
            .map(|a| rotate_about(from, Vec3::ZERO, axis, a) + centre)
            .collect()
    };
    let square = |up: [f64; 4]| {
        let corners = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)];
        corners
            .iter()
            .zip(up)
            .map(|((x, y), z)| v(*x, *y, z))
            .collect::<Vec<Vec3>>()
    };
    let loop_up_and_down = square([2.0, -2.0, 2.0, -2.0]);
    for y in [100.0, -100.0] {
        let upright = ring(v(-8.0, y, 0.0), v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0));
        assert!(
            inside(&loop_up_and_down, &[upright], 1e-3).is_empty(),
            "{y}"
        );
    }
    let leaning = square([200.0, 200.0, 240.0, 200.0]);
    let flat = ring(Vec3::ZERO, v(0.0, 0.0, 1.0), v(5.0, 0.0, 0.0));
    assert_eq!(inside(&leaning, &[flat], 1e-3), [0]);
}

/// A U, 20 × 20 with a notch 6 wide from the top to its middle, one corner 1 higher. A triangle of
/// lines from arm to arm has its corners inside and its top side across the notch: not inside it,
/// also where the notch has a tip that comes up to that side's middle. One under the notch is, one
/// in an arm, one with a side along the notch's floor, and a diamond with its corners on the
/// outline. A copy of the outline, where its corners are level, is on it all along.
#[test]
fn a_loop_across_a_notch_of_the_outline_is_not_inside_it() {
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let sides = |p: &[Vec3]| -> Vec<Vec<Vec3>> {
        let next = p.iter().cycle().skip(1);
        p.iter().zip(next).map(|(a, b)| vec![*a, *b]).collect()
    };
    let notched = |floor: &[Vec3], up: f64| -> Vec<Vec3> {
        let right = [v(-10.0, -10.0), v(10.0, -10.0), v(10.0, 10.0), v(3.0, 10.0)];
        let left = [v(-3.0, 10.0), Vec3::new(-10.0, 10.0, up)];
        [&right[..], floor, &left].concat()
    };
    let floor = [v(3.0, 0.0), v(-3.0, 0.0)];
    let tip = [v(3.0, 0.0), v(0.0, 5.0), v(-3.0, 0.0)];
    let across = [v(-8.0, 5.0), v(8.0, 5.0), v(0.0, -5.0)];
    for floor in [&floor[..], &tip] {
        let outline = notched(floor, 1.0);
        let back: Vec<Vec3> = outline.iter().rev().copied().collect();
        for outline in [outline, back] {
            assert!(inside(&outline, &sides(&across), 1e-3).is_empty());
            for within in [
                [v(-8.0, -1.0), v(8.0, -1.0), v(0.0, -5.0)],
                [v(-8.0, 5.0), v(-4.0, 5.0), v(-5.0, -5.0)],
                [v(-8.0, 0.0), v(8.0, 0.0), v(0.0, -5.0)],
            ] {
                assert_eq!(
                    inside(&outline, &sides(&within), 1e-3),
                    [0, 1, 2],
                    "{within:?}"
                );
            }
        }
    }
    let outline = notched(&floor, 1.0);
    let diamond = [v(0.0, -10.0), v(10.0, 0.0), v(0.0, 0.0), v(-10.0, 0.0)];
    assert_eq!(inside(&outline, &sides(&diamond), 1e-3), [0, 1, 2, 3]);
    let level = notched(&floor, 0.0);
    assert!(inside(&level, &sides(&level), 1e-3).is_empty());
}

/// A ring of radius 1 that comes within 0.002 of a half circle of radius 10, inside it: seen with
/// the outline's points 0.01 off their chords, 36 of them, it sticks out of a chord by 0.0075, more
/// than the 0.001 by which two curves meet; with the points a quarter of that off it is inside.
#[test]
fn a_ring_close_to_a_curved_side_is_inside_where_the_points_are_close() {
    let arc = |radius: f64| PathSpan::Arc {
        a: Vec3::new(radius, 0.0, 0.0),
        center: Vec3::ZERO,
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: PI,
    };
    let z = Vec3::new(0.0, 0.0, 1.0);
    let top = rotate_about(
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::ZERO,
        z,
        92.5_f64.to_radians(),
    );
    let ring: Vec<Vec3> = (0..=512)
        .map(|k| PI * f64::from(k % 512) / 256.0)
        .map(|a| top * 8.998 + rotate_about(top, Vec3::ZERO, z, a))
        .collect();
    let seen = |tol: f64| {
        let mut outline = vec![arc(10.0).start()];
        outline.extend(arc(10.0).points_within(tol).0);
        outline.push(Vec3::new(-10.0, -10.0, 2.0));
        outline.push(Vec3::new(10.0, -10.0, 0.0));
        inside(&outline, std::slice::from_ref(&ring), 1e-3)
    };
    assert!(seen(1e-2).is_empty());
    assert_eq!(seen(0.25e-3), [0]);
}

/// The same half circle with a radius of 1e6, where the most points there are leave its chords 0.0046
/// off it: a ring of radius 1 that comes within 0.001 of it, over the middle of a chord, sticks out of
/// that chord by 0.0036. It is a hole all the same, looked at as coarsely as the points are.
#[test]
fn a_ring_close_to_a_side_too_large_for_its_points_is_inside() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let arc = PathSpan::Arc {
        a: Vec3::new(1e6, 0.0, 0.0),
        center: Vec3::ZERO,
        axis: z,
        angle: PI,
    };
    let (points, off) = arc.points_within(0.25e-3);
    let mut outline = vec![arc.start()];
    outline.extend(points);
    outline.push(Vec3::new(-1e6, -10.0, 2.0));
    outline.push(Vec3::new(1e6, -10.0, 0.0));
    // The middle of the chord after the 8192nd point of 16384, which is at a quarter turn.
    let out = rotate_about(
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::ZERO,
        z,
        PI * 8192.5 / 16384.0,
    );
    let ring: Vec<Vec3> = (0..=512)
        .map(|k| PI * f64::from(k % 512) / 256.0)
        .map(|a| out * (1e6 - 1.001) + rotate_about(out, Vec3::ZERO, z, a))
        .collect();
    let seen = |near: f64| {
        loops_inside(&outline, std::slice::from_ref(&ring), 1e-3, near, &|| false).unwrap()
    };
    assert!(seen(1e-3).is_empty());
    assert_eq!(seen(4.0 * off), [0]);
}

/// Curves that lead to and fro on one another go round nothing, so they are no hole: a line drawn
/// twice, the second time back or as two halves, one that goes out and back by itself, three lines
/// from one point each drawn twice, and an arc drawn twice with other points along it, within 0.001.
/// Two arcs between the same ends do, 0.005 apart at their middles; so does a figure of eight, whose
/// two sides have areas that cancel, as one curve and as two, and a triangle with one side drawn twice.
/// A line back that starts 0.0008 beside the end of the line there, which still meets it, is no hole.
#[test]
fn curves_that_lead_back_along_themselves_are_not_a_hole() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let outline = [
        v(-10.0, -10.0, 2.0),
        v(10.0, -10.0, -2.0),
        v(10.0, 10.0, 2.0),
        v(-10.0, 10.0, -2.0),
    ];
    let (a, b, c) = (v(1.0, 1.0, 0.0), v(2.0, 1.0, 0.0), v(1.0, 3.0, 0.0));
    let middle = v(1.5, 1.0, 0.0);
    // A flat arc over the line from (-4, 0) to (4, 0), `rise` high, by `n` chords.
    let arc = |rise: f64, n: u32| -> Vec<Vec3> {
        (0..=n)
            .map(|k| f64::from(k) / f64::from(n))
            .map(|t| v(8.0 * t - 4.0, 4.0 * rise * t * (1.0 - t), 0.0))
            .collect()
    };
    let star: Vec<Vec<Vec3>> = [b, c, v(-3.0, 1.0, 0.0)]
        .into_iter()
        .flat_map(|p| [vec![a, p], vec![p, a]])
        .collect();
    let nothing = [
        vec![vec![a, b], vec![b, a]],
        vec![vec![a, b], vec![b + v(0.0, 8e-4, 0.0), a]],
        vec![vec![a, b], vec![a, b]],
        vec![vec![a, b], vec![b, middle], vec![middle, a]],
        vec![vec![a, b, a]],
        star,
        vec![arc(2.0, 256), arc(2.0, 200)],
    ];
    for curves in &nothing {
        assert!(inside(&outline, curves, 1e-3).is_empty(), "{curves:?}");
    }
    assert_eq!(
        inside(&outline, &[arc(2.0, 256), arc(2.005, 256)], 1e-3),
        [0, 1]
    );
    let eight = [
        v(0.0, 0.0, 0.0),
        v(3.0, 2.0, 0.0),
        v(3.0, -2.0, 0.0),
        v(-3.0, 2.0, 0.0),
        v(-3.0, -2.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    assert_eq!(inside(&outline, &[eight.to_vec()], 1e-3), [0]);
    let halves = [eight[..3].to_vec(), eight[2..].to_vec()];
    assert_eq!(inside(&outline, &halves, 1e-3), [0, 1]);
    let twice = [vec![a, b], vec![b, a], vec![b, c], vec![c, a]];
    assert_eq!(inside(&outline, &twice, 1e-3), [0, 1, 2, 3]);
}

/// A figure of eight that stands upright in the plane y = 0 over a bent outline, which is seen from
/// above: its corners (x, z) are (0, 0), (3, 2), (3, -2), (-3, 2) and (-3, -2), whose products
/// x·z' - x'·z add up to 0 - 12 + 0 + 12 + 0, so it has no area, and from above it is a line gone
/// over there and back. It goes round its two halves all the same, as one curve and as two, and
/// also turned to stand along x = y. Outside the outline it is no hole. An upright line there and
/// back, and an upright arc drawn twice with other points along it, go round nothing.
#[test]
fn an_upright_figure_of_eight_is_inside_and_an_upright_line_back_is_not() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let outline = [
        v(-10.0, -10.0, 2.0),
        v(10.0, -10.0, -2.0),
        v(10.0, 10.0, 2.0),
        v(-10.0, 10.0, -2.0),
    ];
    let corners = [
        (0.0, 0.0),
        (3.0, 2.0),
        (3.0, -2.0),
        (-3.0, 2.0),
        (-3.0, -2.0),
        (0.0, 0.0),
    ];
    for along in [v(1.0, 0.0, 0.0), v(0.6, 0.8, 0.0)] {
        let eight = corners.map(|(x, z)| along * x + v(0.0, 0.0, z));
        assert_eq!(inside(&outline, &[eight.to_vec()], 1e-3), [0]);
        let halves = [eight[..3].to_vec(), eight[2..].to_vec()];
        assert_eq!(inside(&outline, &halves, 1e-3), [0, 1]);
        let beside = eight.map(|p| p + v(20.0, 0.0, 0.0));
        assert!(inside(&outline, &[beside.to_vec()], 1e-3).is_empty());
    }
    let (a, b) = (v(1.0, 1.0, 0.0), v(2.0, 1.0, 3.0));
    assert!(inside(&outline, &[vec![a, b, a]], 1e-3).is_empty());
    let arc = |n: u32| -> Vec<Vec3> {
        (0..=n)
            .map(|k| f64::from(k) / f64::from(n))
            .map(|t| v(8.0 * t - 4.0, 0.0, 8.0 * t * (1.0 - t)))
            .collect()
    };
    assert!(inside(&outline, &[arc(256), arc(200)], 1e-3).is_empty());
}

/// A figure of eight that one curve runs through two or three times the same way is the same hole as run
/// through once, flat and upright: its areas cancel as often as it is run, and every side has another
/// along it, but none leads back. Run there and back, it goes round nothing.
#[test]
fn a_figure_of_eight_run_through_twice_is_inside() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let outline = [
        v(-10.0, -10.0, 2.0),
        v(10.0, -10.0, -2.0),
        v(10.0, 10.0, 2.0),
        v(-10.0, 10.0, -2.0),
    ];
    let corners = [
        (0.0, 0.0),
        (3.0, 2.0),
        (3.0, -2.0),
        (-3.0, 2.0),
        (-3.0, -2.0),
        (0.0, 0.0),
    ];
    for across in [v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] {
        let once = corners.map(|(x, w)| v(x, 0.0, 0.0) + across * w).to_vec();
        let twice = [&once[..], &once[1..]].concat();
        let thrice = [&twice[..], &once[1..]].concat();
        for run in [&once, &twice, &thrice] {
            assert_eq!(inside(&outline, std::slice::from_ref(run), 1e-3), [0]);
        }
        let back: Vec<Vec3> = once.iter().rev().copied().collect();
        let there_and_back = [&once[..], &back[1..]].concat();
        assert!(inside(&outline, &[there_and_back], 1e-3).is_empty());
    }
}

/// Triangles that all start and end at one point inside the outline, each in a plane of its own: seen
/// along the outline's own direction all of them are found, so no other direction is looked in. For n
/// of them the stop is asked for n times as each is seen, 2n times for their ends in each of three
/// looks for ends that meet, and once for the first one that goes round something: 7n + 1. Looking
/// square to the planes of the pairs as well, as before, asks more than n times for each plane.
#[test]
fn loops_found_in_the_first_direction_are_not_looked_for_in_others() {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let outline = [
        v(-10.0, -10.0, 0.0),
        v(10.0, -10.0, 0.0),
        v(10.0, 10.0, 0.0),
        v(-10.0, 10.0, 0.0),
    ];
    for n in [5_u32, 20, 40] {
        let triangles: Vec<Vec<Vec3>> = (0..n)
            .map(|k| {
                let turned = |p| rotate_about(p, Vec3::ZERO, v(0.0, 0.0, 1.0), 0.1 * f64::from(k));
                let (a, b) = (turned(v(3.0, 0.0, 0.5)), turned(v(0.0, 3.0, -0.5)));
                vec![Vec3::ZERO, a, b, Vec3::ZERO]
            })
            .collect();
        let asked = std::cell::Cell::new(0);
        let count = || {
            asked.set(asked.get() + 1);
            false
        };
        let found = loops_inside(&outline, &triangles, 1e-3, 1e-3, &count).unwrap();
        assert_eq!(found, (0..triangles.len()).collect::<Vec<_>>());
        assert_eq!(asked.get(), 7 * n + 1, "{n}");
    }
}

/// Many curves that end at one point: 600 lines from it, each other end loose, close nothing, and with
/// two of them joined by a line those three are a triangle. (Every end once kept a list of all the
/// others there, 360 000.)
#[test]
fn many_lines_from_one_point_close_nothing() {
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let outline = [
        v(-10.0, -10.0),
        v(10.0, -10.0),
        v(10.0, 10.0),
        v(-10.0, 10.0),
    ];
    let tip = |k: u32| {
        rotate_about(
            v(5.0, 0.0),
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
            2e-3 * f64::from(k),
        )
    };
    let mut lines: Vec<Vec<Vec3>> = (0..600).map(|k| vec![Vec3::ZERO, tip(k)]).collect();
    assert!(inside(&outline, &lines, 1e-3).is_empty());
    lines.push(vec![tip(7), tip(500)]);
    assert_eq!(inside(&outline, &lines, 1e-3), [7, 500, 600]);
}

/// The look for loops inside stops the first time it is told to, whichever time that is: at the
/// first, at the last, and with curves that close nothing.
#[test]
fn a_look_for_loops_inside_can_be_stopped() {
    let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let outline = [
        v(-10.0, -10.0),
        v(10.0, -10.0),
        v(10.0, 10.0),
        v(-10.0, 10.0),
    ];
    let (a, b, c) = (v(0.0, 0.0), v(3.0, 0.0), v(0.0, 3.0));
    let triangle = [vec![a, b], vec![b, c], vec![c, a]];
    let loose = [vec![a, b]];
    for (curves, closed) in [(&triangle[..], vec![0, 1, 2]), (&loose[..], vec![])] {
        // Told to stop at the `stop`th time it asks, and how often it asked.
        let look = |stop: usize| {
            let asked = std::cell::Cell::new(0);
            let cancelled = || {
                asked.set(asked.get() + 1);
                asked.get() == stop
            };
            let found = loops_inside(&outline, curves, 1e-3, 1e-3, &cancelled);
            (found, asked.get())
        };
        let (found, times) = look(0);
        assert_eq!(found, Ok(closed));
        assert!(times > curves.len(), "{times}");
        for stop in 1..=times {
            assert_eq!(look(stop), (Err(Cancelled), stop));
        }
    }
}
