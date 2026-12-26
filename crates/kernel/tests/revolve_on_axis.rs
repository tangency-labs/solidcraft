//! Revolves of profiles with an edge on the axis that come back to it along a curve or a line
//! (#1853): a half slot about its centreline, a quarter disc and a bullet whose arc ends on the
//! axis, a drill point whose tip does. Their volumes are analytic, and a half slot revolved about
//! a centreline lying in a face of a plate, as a cut, takes what it should.

use solidcraft_geom::MeshGeom;
use solidcraft_kernel::{BoolOp, boolean, box_solid, measure, revolve};
use solidcraft_math::det::DetMath;
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

const R: f64 = 3.0;

fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
    Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
}

/// A quarter of a circle of radius `R` about `c`, counter-clockwise from `start`.
fn quarter(c: (f64, f64), start: f64) -> Seg2 {
    Seg2::Arc { center: Vec2::new(c.0, c.1), radius: R, start, sweep: FRAC_PI_2 }
}

fn region(segs: Vec<Seg2>) -> Region2 {
    Region2 { outer: Loop2 { segs }, holes: vec![] }
}

/// Half a slot (radius `R`, centres 14 apart) cut along its centreline on the x axis.
fn half_slot() -> Region2 {
    region(vec![line((0.0, 0.0), (20.0, 0.0)), quarter((17.0, 0.0), 0.0), line((17.0, R), (3.0, R)), quarter((3.0, 0.0), FRAC_PI_2)])
}

#[test]
fn revolves_that_end_on_the_axis_along_a_curve_have_their_volume() {
    let sphere = 4.0 / 3.0 * PI * R.det_powi(3);
    let cylinder = PI * R * R * 14.0;
    let shapes = [
        ("half slot", half_slot(), cylinder + sphere),
        ("quarter disc", region(vec![line((-R, 0.0), (0.0, 0.0)), line((0.0, 0.0), (0.0, R)), quarter((0.0, 0.0), FRAC_PI_2)]), sphere / 2.0),
        (
            "bullet",
            region(vec![line((0.0, 0.0), (17.0, 0.0)), line((17.0, 0.0), (17.0, R)), line((17.0, R), (3.0, R)), quarter((3.0, 0.0), FRAC_PI_2)]),
            cylinder + sphere / 2.0,
        ),
        // A drill point: a line coming back to the axis (a full turn keeps truck's cone).
        (
            "drill point",
            region(vec![line((0.0, 0.0), (20.0, 0.0)), line((20.0, 0.0), (20.0, R)), line((20.0, R), (3.0, R)), line((3.0, R), (0.0, 0.0))]),
            PI * R * R * 17.0 + PI * R * R * 3.0 / 3.0,
        ),
    ];
    // The plane through the origin, and one moved and turned away from it.
    let planes = [Plane::XY, Plane { origin: Vec3::new(5.0, 7.0, 10.0), x: Vec3::Y, y: Vec3::Z }];
    for (name, r, full) in &shapes {
        for plane in &planes {
            for turn in [FRAC_PI_2, PI, -PI, TAU] {
                let body = revolve(plane, std::slice::from_ref(r), Vec2::ZERO, Vec2::new(1.0, 0.0), turn).unwrap().pop().unwrap();
                assert!(body.validity().is_empty(), "{name}, {turn}: {:?}", body.validity());
                let want = full * turn.abs() / TAU;
                let got = measure(&body).unwrap().volume;
                assert!((got - want).abs() < 1e-3 * want, "{name} turned {turn} on {:?}: {got} instead of {want}", plane.origin);
            }
        }
    }
}

#[test]
fn a_half_slot_revolved_about_a_centreline_in_a_face_cuts_it() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
    let whole = measure(&plate).unwrap().volume;
    // The half slot from x = 10 to 30 with its centreline on y = 10 of the top face; the plate
    // holds the half of the capsule below it.
    let inside = (PI * R * R * 14.0 + 4.0 / 3.0 * PI * R.det_powi(3)) / 2.0;
    let r = half_slot();
    // The sketch plane facing out of the plate and into it (its y running the other way).
    for flip in [1.0, -1.0] {
        let plane = Plane { origin: Vec3::new(10.0, 10.0, 10.0), x: Vec3::X, y: Vec3::Y * flip };
        for turn in [PI, -PI, TAU] {
            let tool = revolve(&plane, std::slice::from_ref(&r), Vec2::ZERO, Vec2::new(1.0, 0.0), turn).unwrap().pop().unwrap();
            // A half turn into the plate, or a full one, cuts a groove; a half turn out of it misses.
            let into = turn.abs() > PI || tool.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap().bounds().min.z < 9.0;
            let cut = boolean(&plate, &tool, BoolOp::Cut).unwrap().unwrap();
            assert!(cut.validity().is_empty(), "flip {flip}, {turn}: {:?}", cut.validity());
            let removed = whole - measure(&cut).unwrap().volume;
            let want = if into { inside } else { 0.0 };
            assert!((removed - want).abs() < 1e-3 * inside, "flip {flip}, turned {turn}: removed {removed} instead of {want}");
        }
    }
}

/// A curved end that the sketch solver left a hair past the axis (tangency-labs/solidcore#3598)
/// goes onto the axis with the line that meets it there, as a corner between two lines
/// does (#17528): the profile revolves to the volume it has drawn exactly on the axis. A profile
/// past the snap reach is still refused.
#[test]
fn a_curved_end_a_hair_past_the_axis_revolves_as_on_it() {
    let sphere = 4.0 / 3.0 * PI * R.det_powi(3);
    // A quarter disc centred `along` the x axis, about it, whose arc runs `past` below it before
    // the line back to the centre: half a sphere. Far along the axis, where the arc's circle meets
    // it is still found (the square of the distance along would round the gap away).
    let quarter_disc = |past: f64, along: f64| {
        let over = (past / R).det_asin();
        let end = (along - R * over.det_cos(), -past);
        let arc = Seg2::Arc { center: Vec2::new(along, 0.0), radius: R, start: FRAC_PI_2, sweep: FRAC_PI_2 + over };
        region(vec![line(end, (along, 0.0)), line((along, 0.0), (along, R)), arc])
    };
    // A quarter of an ellipse 200 by 100 about its minor axis (x = 0), its minor end `past` the
    // axis as a dimensioned ellipse not held horizontal leaves it (#3598): half an ellipsoid.
    let quarter_ellipse = |past: f64| {
        let conic = Seg2::Conic { a: Vec2::new(200.0, 0.0), apex: Vec2::new(200.0, 100.0), b: Vec2::new(-past, 100.0), w: FRAC_1_SQRT_2 };
        region(vec![line((0.0, 0.0), (200.0, 0.0)), conic, line((-past, 100.0), (0.0, 0.0))])
    };
    let half_ellipsoid = 2.0 / 3.0 * PI * 200.0 * 200.0 * 100.0;
    let x = Vec2::new(1.0, 0.0);
    let y = Vec2::new(0.0, 1.0);
    let mut failed = Vec::new();
    for past in [1e-8, 1e-6, 1e-5, 5e-5, 9e-5] {
        for (name, r, axis, full) in [
            ("quarter disc", quarter_disc(past, 0.0), x, sphere / 2.0),
            ("quarter disc 1e3 along", quarter_disc(past, 1e3), x, sphere / 2.0),
            ("quarter disc 1e5 along", quarter_disc(past, 1e5), x, sphere / 2.0),
            ("quarter ellipse", quarter_ellipse(past), y, half_ellipsoid),
        ] {
            for turn in [PI, TAU] {
                let built = revolve(&Plane::XY, std::slice::from_ref(&r), Vec2::ZERO, axis, turn);
                let body = match built {
                    Ok(mut v) if v.len() == 1 => v.remove(0),
                    other => {
                        failed.push(format!("{name} {past} past the axis, turned {turn}: {:?}", other.map(|v| v.len())));
                        continue;
                    }
                };
                if !body.validity().is_empty() {
                    failed.push(format!("{name} {past} past the axis, turned {turn}: {:?}", body.validity()));
                    continue;
                }
                let want = full * turn / TAU;
                let got = measure(&body).unwrap().volume;
                if (got - want).abs() > 1e-4 * want {
                    failed.push(format!("{name} {past} past the axis, turned {turn}: {got} instead of {want}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    // Just outside the snap reach, as well as far past it, both still cross the axis.
    for past in [1.5e-4, 2e-4, 0.01] {
        for (name, r, axis) in [("quarter disc", quarter_disc(past, 0.0), x), ("quarter ellipse", quarter_ellipse(past), y)] {
            let refused = revolve(&Plane::XY, std::slice::from_ref(&r), Vec2::ZERO, axis, TAU);
            assert!(
                refused.as_ref().is_err_and(|e| e.to_string().contains("crosses the revolve axis")),
                "{name} {past} past the axis: {:?}",
                refused.map(|v| v.len())
            );
        }
    }
}

/// The snap answers alike on either side of the kernel's own resolution (1e-5), where scx's revolve
/// takes an end past the axis by itself, and refuses one beyond it: a disc, an ellipse and a
/// spline each give the solid they give drawn exactly on the axis, and past the snap reach none
/// does, at a half turn as at a full one (tangency-labs/solidcore#3598).
#[test]
fn an_end_past_the_axis_gives_the_same_solid_on_either_side_of_the_kernel_s_resolution() {
    let p = Vec2::new;
    let disc = |past: f64| {
        let over = (past / R).det_asin();
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: R, start: 0.0, sweep: FRAC_PI_2 + over };
        region(vec![line((0.0, 0.0), (R, 0.0)), arc, line((-past, R * over.det_cos()), (0.0, 0.0))])
    };
    let ellipse = |past: f64| {
        let conic = Seg2::Conic { a: p(200.0, 0.0), apex: p(200.0, 100.0), b: p(-past, 100.0), w: FRAC_1_SQRT_2 };
        region(vec![line((0.0, 0.0), (200.0, 0.0)), conic, line((-past, 100.0), (0.0, 0.0))])
    };
    let spline = |past: f64| {
        let cubic = Seg2::Cubic { p0: p(-past, 0.0), p1: p(1.0, 1.0), p2: p(2.0, 2.0), p3: p(2.0, 3.0) };
        region(vec![cubic, line((2.0, 3.0), (-past, 0.0))])
    };
    let shapes: [(&str, &dyn Fn(f64) -> Region2); 3] = [("disc", &disc), ("ellipse", &ellipse), ("spline", &spline)];
    for (name, shape) in shapes {
        for turn in [PI, TAU] {
            let turned = |past: f64| revolve(&Plane::XY, &[shape(past)], Vec2::ZERO, Vec2::new(0.0, 1.0), turn);
            let solid = |past: f64| {
                let mut bodies = turned(past).unwrap_or_else(|e| panic!("{name} {past} past the axis, turned {turn}: {e}"));
                assert_eq!(bodies.len(), 1, "{name} {past} past the axis, turned {turn}");
                let body = bodies.remove(0);
                assert!(body.validity().is_empty(), "{name} {past} past the axis, turned {turn}: {:?}", body.validity());
                (body.face_count(), measure(&body).unwrap().volume)
            };
            let (faces, volume) = solid(0.0);
            for past in [1e-8, 1e-6, 9e-6, 1.1e-5, 5e-5, 9e-5] {
                let (f, v) = solid(past);
                assert_eq!(f, faces, "{name} {past} past the axis, turned {turn}");
                assert!((v - volume).abs() <= 1e-9 * volume, "{name} {past} past the axis, turned {turn}: {v} instead of {volume}");
            }
            let refused = turned(1.5e-4);
            assert!(
                refused.as_ref().is_err_and(|e| e.to_string().contains("crosses the revolve axis")),
                "{name} 1.5e-4 past the axis, turned {turn}: {:?}",
                refused.map(|v| v.len())
            );
        }
    }
}

/// A profile on both sides of the axis is refused with how far it reaches past it and where
/// (#36199): the side it reaches less far on is the part past the axis, as moving the profile that
/// far clears the axis. A curve's reach is its own, not that of points along it; the point named is
/// one near its farthest.
#[test]
fn a_profile_past_the_axis_is_refused_with_how_far_and_where() {
    // A rectangle 20 high from x = `left` to `right`, about the y axis.
    let rect = |left: f64, right: f64| {
        region(vec![
            line((left, 0.0), (right, 0.0)),
            line((right, 0.0), (right, 20.0)),
            line((right, 20.0), (left, 20.0)),
            line((left, 20.0), (left, 0.0)),
        ])
    };
    // A circle of radius 5 about (`x`, 5), drawn from the angle `start`.
    let circle = |x: f64, start: f64| region(vec![Seg2::Arc { center: Vec2::new(x, 5.0), radius: 5.0, start, sweep: TAU }]);
    for (name, r, says) in [
        ("3 mm past", rect(-3.0, 10.0), "it reaches 3 mm past it, near (-3, 0)"),
        ("a hair past", rect(-0.0002, 10.0), "it reaches 0.0002 mm past it, near (-0.0002, 0)"),
        ("mostly on the other side", rect(-10.0, 3.0), "it reaches 3 mm past it, near (3, 0)"),
        // The leftmost point is at x = 2 - 5; the point named is within 0.001 mm of that.
        ("circle", circle(2.0, 0.3), "it reaches 3 mm past it, near (-2.999"),
        // Too little to show in six decimals is not said to be 0.
        ("circle 3e-7 past", circle(5.0 - 3e-7, PI), "it reaches under 0.000001 mm past it, near (0, 5)"),
    ] {
        // Whichever way the axis runs.
        for axis in [Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)] {
            let refused = revolve(&Plane::XZ, std::slice::from_ref(&r), Vec2::ZERO, axis, TAU).map(|v| v.len()).map_err(|e| e.to_string());
            let wanted = format!("invalid input: the profile crosses the revolve axis: {says}");
            assert!(refused.as_ref().is_err_and(|e| e.starts_with(&wanted)), "{name}, {axis:?}: {refused:?}");
        }
    }
    // Within the snap reach the edge goes onto the axis, and the rectangle turns into a cylinder.
    let body = revolve(&Plane::XZ, &[rect(-0.00005, 10.0)], Vec2::ZERO, Vec2::new(0.0, 1.0), TAU).unwrap().pop().unwrap();
    let (got, want) = (measure(&body).unwrap().volume, PI * 100.0 * 20.0);
    assert!((got - want).abs() < 1e-6 * want, "{got} instead of {want}");
}

/// A profile that stops short of the axis on purpose keeps its gap (#3598 moves only ends past
/// the axis): a flat strip `gap` above the x axis between two quarter-circle conics, with square
/// shoulders above, revolves into a ring whose bore has that radius, one face per segment.
#[test]
fn a_profile_a_hair_short_of_the_axis_keeps_its_gap() {
    for gap in [1e-5, 5e-5, 9e-5] {
        let corner = |a: (f64, f64), apex: (f64, f64), b: (f64, f64)| Seg2::Conic {
            a: Vec2::new(a.0, a.1),
            apex: Vec2::new(apex.0, apex.1),
            b: Vec2::new(b.0, b.1),
            w: FRAC_1_SQRT_2,
        };
        let r = region(vec![
            line((-5.0, gap), (5.0, gap)),
            corner((5.0, gap), (6.0, gap), (6.0, gap + 1.0)),
            line((6.0, gap + 1.0), (6.0, 3.0)),
            line((6.0, 3.0), (-6.0, 3.0)),
            line((-6.0, 3.0), (-6.0, gap + 1.0)),
            corner((-6.0, gap + 1.0), (-6.0, gap), (-5.0, gap)),
        ]);
        let bodies = revolve(&Plane::XY, std::slice::from_ref(&r), Vec2::ZERO, Vec2::new(1.0, 0.0), TAU).unwrap_or_else(|e| panic!("{gap}: {e}"));
        assert_eq!(bodies.len(), 1, "{gap}");
        let body = &bodies[0];
        assert!(body.validity().is_empty(), "{gap}: {:?}", body.validity());
        assert_eq!(body.face_count(), 6, "{gap}: the bore was closed");
    }
}

/// Two spans of one spline whose start the sketch left a hair past the axis, closed by a line:
/// the start goes onto the axis and the spans still turn as one face. Whether two segments are
/// one curve is asked of the segments as drawn, as the app's matcher only knows those: asked of
/// the moved span, it says no, and the spline turned into a face per span (the third review of
/// tangency-labs/solidcore#3598).
#[test]
fn a_spline_moved_onto_the_axis_still_turns_as_one_face() {
    use solidcraft_geom::prelude::*;
    let p = Vec2::new;
    for past in [0.0, 4e-5] {
        let spans = [
            Seg2::Cubic { p0: p(0.0, -past), p1: p(1.0, 1.0), p2: p(2.0, 2.0), p3: p(3.0, 2.0) },
            Seg2::Cubic { p0: p(3.0, 2.0), p1: p(4.0, 2.0), p2: p(5.0, 1.7), p3: p(6.0, 1.0) },
        ];
        // As the app asks: is each segment, either way round, a span the sketch drew?
        let drawn = |s: &Seg2| spans.iter().any(|d| d == s || d.reversed() == *s);
        let one_curve = |s: &Seg2, t: &Seg2| drawn(s) && drawn(t);
        let r = region(vec![spans[0], spans[1], line((6.0, 1.0), (0.0, -past))]);
        for turn in [PI, TAU] {
            let body =
                solidcraft_kernel::revolve_whole_sides(&Plane::XY, std::slice::from_ref(&r), Vec2::ZERO, Vec2::new(1.0, 0.0), turn, &one_curve)
                    .unwrap()
                    .pop()
                    .unwrap();
            // The spline's face and the line's cone, and a full turn has no ends.
            let ends = if turn == TAU { 0 } else { 2 };
            assert_eq!(body.face_count(), 2 + ends, "{past} turned {turn}");
        }
    }
}

/// A side a hair off square to the axis, 1e-9 over its height of 0.01: the kernel makes a circle
/// whose axes are off square by more than a record may hold, and the body is still read back.
/// The volumes are Pappus's (the outline's area times its centroid's path).
#[test]
fn a_circle_made_a_little_off_square_is_read_back() {
    for (dx, want) in [(0.0, 61.308_285_354_560), (1e-9, 61.308_285_361_644), (-1e-9, 61.308_285_347_476), (1e-7, 61.308_286_062_989)] {
        let pts = [(0.0, 0.0), (6.0, 0.0), (6.0, 1.0), (6.0 + dx, 1.01), (5.0, 2.5), (0.0, 1.0)];
        let outline = Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y)));
        let body = revolve(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], Vec2::ZERO, Vec2::new(1.0, 0.0), TAU);
        let body = body.unwrap_or_else(|e| panic!("dx {dx:e}: {e}")).pop().unwrap();
        assert!(body.validity().is_empty(), "dx {dx:e}: {:?}", body.validity());
        assert!(body.history().is_some(), "dx {dx:e}: no face history");
        let v = measure(&body).unwrap().volume;
        assert!((v - want).abs() < 1e-9 * want, "dx {dx:e}: volume {v}, want {want}");
    }
}
