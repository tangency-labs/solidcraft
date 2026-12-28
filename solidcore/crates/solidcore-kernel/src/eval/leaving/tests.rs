use super::*;
use crate::eval::geometry::{Frame, Surface};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, PI};

/// The frame of the world axes at the origin.
fn world() -> Frame {
    Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

/// The cylinder of radius 10 about +z.
fn cylinder() -> SurfaceEval {
    cylinder_of(10.0)
}

/// The cylinder of radius `radius` about +z.
fn cylinder_of(radius: f64) -> SurfaceEval {
    SurfaceEval::new(&Surface::Cylinder {
        frame: world(),
        radius,
    })
    .unwrap()
}

/// The point of [`cylinder`] at angle `u` and height `z`.
fn on(u: f64, z: f64) -> Vec3 {
    let (s, c) = det::sin_cos(u);
    Vec3::new(10.0 * c, 10.0 * s, z)
}

/// A strip of the cylinder from 0 to 90° has its normal outward and its outer loop anticlockwise
/// about it, so up (+z) the edge at 90°: it is left along −x there, the way angles grow. Its edge
/// at 0°, run down, is left along −y. A ruling 90° from the normal is that same way; 60° from
/// it, cos 60° of the normal (+y at 90°) and sin 60° of the way out; on a face against its
/// surface the normal's part turns over.
#[test]
fn a_face_is_left_away_from_itself_square_to_its_edge() {
    let c = cylinder();
    let near = |a: Option<Vec3>, b: Vec3| assert!(a.unwrap().dist(b) < 1e-12, "{a:?} {b:?}");
    let up = Vec3::new(0.0, 0.0, 3.0);
    let end = on(FRAC_PI_2, 5.0);
    near(
        c.leaving_direction(end, up, None),
        Vec3::new(-1.0, 0.0, 0.0),
    );
    near(
        c.leaving_direction(on(0.0, 5.0), up * -1.0, None),
        Vec3::new(0.0, -1.0, 0.0),
    );
    let ruling = |from_normal: f64, forward: bool| {
        c.leaving_direction(
            end,
            up,
            Some(Ruling {
                from_normal,
                forward,
            }),
        )
    };
    let half_root_3 = 0.75_f64.sqrt();
    near(ruling(FRAC_PI_2, true), Vec3::new(-1.0, 0.0, 0.0));
    near(ruling(FRAC_PI_3, true), Vec3::new(-half_root_3, 0.5, 0.0));
    near(ruling(FRAC_PI_3, false), Vec3::new(-half_root_3, -0.5, 0.0));
    assert_eq!(c.leaving_direction(end, Vec3::ZERO, None), None);
}

/// From 90° on the cylinder toward an angle past it, the plane through that point square to −x is
/// met first there up to 180°, where the surface turns back: 170° is reached. 200° is not: its
/// plane is met at 160°; nor 269.5°, met at 90.5°, before the first of the places read.
/// Just past the turn, at 180.5°, the meeting at 179.5° lies between the last place read and the
/// point, and the way the surface comes to the point tells it. A point off the cylinder, or a
/// plane surface, gives none.
#[test]
fn a_cylinder_turns_back_through_the_plane_past_a_quarter_turn() {
    let c = cylinder();
    let deg = PI / 180.0;
    let (from, normal) = (on(90.0 * deg, 5.0), Vec3::new(-1.0, 0.0, 0.0));
    let met = |to: Vec3| c.meets_plane_before(from, to, normal, 1e-6);
    assert_eq!(met(on(120.0 * deg, 5.0)), None);
    assert_eq!(met(on(170.0 * deg, 12.0)), None);
    for (to, meeting) in [(200.0, 160.0), (269.5, 90.5)] {
        let before = met(on(to * deg, 5.0)).unwrap();
        assert!(before.dist(on(meeting * deg, 5.0)) < 1e-9, "{before:?}");
    }
    assert!(met(on(180.5 * deg, 5.0)).is_some());
    assert_eq!(met(on(200.0 * deg, 5.0) * 1.01), None, "off the cylinder");
    let flat = SurfaceEval::new(&Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    })
    .unwrap();
    let ahead = Vec3::new(-7.0, 0.0, 0.0);
    assert_eq!(
        flat.meets_plane_before(Vec3::ZERO, ahead, normal, 1e-6),
        None
    );
}

/// The XY plane with axes 2e-6 long, whose cross product is 4e-12 long, is the plane: the edge
/// x = 20 run up is left along +x, as with unit axes. An edge's tangent 1e-12 long is one too. Two
/// axes one way (1e-10 off) span no plane, however long they are, and a sphere has no normal of
/// its own at its pole, where the derivative round the axis is 6e-17 of its radius.
#[test]
fn a_faces_way_out_does_not_depend_on_the_scale_of_its_parameters() {
    let plane = |u_axis: [f64; 3], v_axis: [f64; 3]| {
        SurfaceEval::new(&Surface::Plane {
            origin: [0.0; 3],
            u_axis,
            v_axis,
        })
        .unwrap()
    };
    let (p, up) = (Vec3::new(20.0, 5.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    for scale in [1.0, 2e-6, 1e-12, 1e6] {
        let flat = plane([scale, 0.0, 0.0], [0.0, scale, 0.0]);
        for along in [up, up * 1e-12] {
            let out = flat.leaving_direction(p, along, None).unwrap();
            assert!(
                out.dist(Vec3::new(1.0, 0.0, 0.0)) < 1e-12,
                "{scale}: {out:?}"
            );
        }
    }
    let one_way = plane([1e6, 0.0, 0.0], [1e6, 1e-4, 0.0]);
    assert_eq!(one_way.leaving_direction(Vec3::ZERO, up, None), None);
    let ball = SurfaceEval::new(&Surface::Sphere {
        frame: world(),
        radius: 10.0,
    })
    .unwrap();
    assert_eq!(
        ball.leaving_direction(Vec3::new(0.0, 0.0, 10.0), up, None),
        None
    );
}

/// A way round the cylinder that climbs as it turns, z = 6u, seen along the normal (0, −0.6, 0.8):
/// 6 (−sin u + 0.8 u) high, whose slope is none where cos u = 0.8. So from −110° toward 60° it rises to
/// 6 (0.6 − 0.8 asin 0.6) at −36.87°, sinks as far past 0, and comes up to 6 (−√3/2 + 0.8 π/3) at 60°,
/// 0.68 lower than the first top. It is met where the plane is passed by a hair less than that
/// and not where by a hair more, and the meeting is on the plane, short of the top.
#[test]
fn a_way_that_only_just_passes_the_plane_between_is_met() {
    let c = cylinder();
    let normal = Vec3::new(0.0, -0.6, 0.8);
    let high = |u: f64| 6.0 * (0.8 * u - det::sin(u));
    let (from, end) = (-110.0 * PI / 180.0, FRAC_PI_3);
    let to = on(end, 6.0 * end);
    let top = -det::asin(0.6);
    let over = high(top) - high(end);
    assert!((over - 0.6808).abs() < 1e-4, "{over}");
    let met = |within: f64| c.meets_plane_before(on(from, 6.0 * from), to, normal, within);
    let before = met(over - 1e-7).unwrap();
    assert!((before - to).dot(normal).abs() < 1e-9, "{before:?}");
    assert!(before.z < 6.0 * top, "{before:?}");
    assert_eq!(met(over + 1e-7), None);
}

/// A way on a torus that passes the plane by 1.21e-5 at the most, over a hundredth of its length
/// (from 0.4688 to 0.4792 of it), and goes back before it comes to `to` from behind: met, on the
/// plane, but not where 1.3e-5 is near enough.
#[test]
fn a_torus_that_passes_the_plane_for_a_moment_is_met() {
    let torus = SurfaceEval::new(&Surface::Torus {
        frame: world(),
        major_radius: 2.0,
        minor_radius: 1.0,
        tube_start: 0.0,
    })
    .unwrap();
    let from = torus.point([0.0, 1.129_964_545_123_778_3]).unwrap();
    let to = torus
        .point([0.593_588_871_247_742_4, 2.852_814_221_575_758])
        .unwrap();
    let normal = Vec3::new(
        0.303_289_350_090_417_9,
        0.942_093_694_480_300_3,
        -0.143_091_023_276_062_52,
    );
    let before = torus.meets_plane_before(from, to, normal, 1e-6).unwrap();
    assert!((before - to).dot(normal).abs() < 1e-9, "{before:?}");
    assert_eq!(torus.meets_plane_before(from, to, normal, 1.3e-5), None);
}

/// How far before the point the meeting lies says whether there is one, not the angle the way comes
/// to the plane at. On a cylinder of radius 1e6 the point 5e-4 round past the turn has its meeting
/// 1e-3 before it, at 5e-10 radians: found. 2e-7 past it the meeting is 4e-7 before: within 1e-6 of
/// the point, so none. The same two lengths on the cylinder of radius 10.
#[test]
fn a_meeting_is_told_by_its_distance_from_the_point_at_any_radius() {
    let normal = Vec3::new(-1.0, 0.0, 0.0);
    for radius in [10.0, 1e6] {
        let c = cylinder_of(radius);
        let at = |u: f64| {
            let (s, c) = det::sin_cos(u);
            Vec3::new(radius * c, radius * s, 5.0)
        };
        for (past, met) in [(5e-4, true), (2e-7, false)] {
            let to = at(PI + past / radius);
            let before = c.meets_plane_before(at(FRAC_PI_2), to, normal, 1e-6);
            assert_eq!(before.is_some(), met, "{radius} {past}: {before:?}");
        }
    }
}
