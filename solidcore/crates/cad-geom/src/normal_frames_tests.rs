use std::convert::Infallible;
use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::{Plane, Vec3};

use super::{
    Foot, NormalsRefused, StationsError, SweepStation, corner_offset, one_normal, plane_at_start,
    station_at_share, stations_on_faces,
};
use crate::det::DetMath;
use crate::path::PathSpan;
use crate::vec_geom::Vec3Geom;

type Stations = Result<Vec<Vec<SweepStation>>, StationsError<Infallible>>;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn line(a: Vec3, b: Vec3) -> PathSpan {
    PathSpan::Line { a, b }
}

fn on(
    path: &[PathSpan],
    corners: &[usize],
    twist: f64,
    faces: impl Fn(Vec3, f64) -> Vec<Foot>,
) -> Stations {
    let mut runs = Vec::new();
    let mut from = 0;
    for c in corners.iter().copied().chain([path.len()]) {
        runs.push(from..c);
        from = c;
    }
    stations_on_faces(path, &runs, twist, 0.01, |asked| {
        Ok(asked.iter().map(|s| faces(s.at, s.half)).collect())
    })
}

fn refusal(s: Stations) -> NormalsRefused {
    match s {
        Err(StationsError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

/// The sphere of `radius` about the origin: the normals at the feet of what lies within `r` of `p`
/// are the directions there from the origin, asin(r / |p|) either way of `p`'s.
fn ball(radius: f64) -> impl Fn(Vec3, f64) -> Vec<Foot> {
    move |p, r| {
        vec![Foot {
            distance: (p.len() - radius).abs(),
            normal: p.normalized(),
            beside: f64::INFINITY,
            room: f64::INFINITY,
            turn: 2.0 * (r / p.len()).min(1.0).det_asin(),
        }]
    }
}

/// A surface without a border through `p`, its normal there `normal`, which turns by `turn` over
/// the stretch asked about.
fn through(normal: Vec3, turn: f64) -> Vec<Foot> {
    vec![Foot {
        distance: 0.0,
        normal: Some(normal),
        beside: f64::INFINITY,
        room: f64::INFINITY,
        turn,
    }]
}

/// The side `x <= 0` of the plane z = 0, facing up, and the side `z <= 0` of the plane x = 0,
/// facing +x: a block's top and front, meeting along the y axis.
fn block(p: Vec3, _: f64) -> Vec<Foot> {
    let far = |a: f64, b: f64| (a * a + b * b).sqrt();
    vec![
        Foot {
            distance: far(p.x.max(0.0), p.z),
            normal: Some(v(0.0, 0.0, 1.0)),
            beside: f64::INFINITY,
            room: far(p.x, p.z),
            turn: 0.0,
        },
        Foot {
            distance: far(p.z.max(0.0), p.x),
            normal: Some(v(1.0, 0.0, 0.0)),
            beside: f64::INFINITY,
            room: far(p.x, p.z),
            turn: 0.0,
        },
    ]
}

/// A circle of latitude 60 degrees on a ball of radius 10 (radius 5, 5√3 up): the normal turns
/// with the point about the ball's axis, so every frame is the first one turned about it, and
/// stands at no point further than a degree from the last.
#[test]
fn a_circle_of_latitude_keeps_the_section_on_the_radius() {
    let up = 5.0 * 3f64.sqrt();
    let arc = PathSpan::Arc {
        a: v(5.0, 0.0, up),
        center: v(0.0, 0.0, up),
        axis: v(0.0, 0.0, 1.0),
        angle: FRAC_PI_2,
    };
    let runs = on(&[arc], &[], 0.0, ball(10.0)).unwrap();
    assert_eq!(runs.len(), 1);
    // A quarter turn about the axis is 90 steps of a degree; halved from 16, 128 of them.
    assert_eq!(runs[0].len(), 129);
    for s in &runs[0] {
        let [t, n, b] = s.frame().unwrap();
        assert!(
            n.dist(s.at * 0.1) < 1e-12 && t.dot(n).abs() < 1e-12,
            "{s:?}"
        );
        // The axis has the same share in the frame at every station: the frame turned about it.
        // At the start t = (0, 1, 0) and n = (1/2, 0, √3/2), so t × n = (√3/2, 0, -1/2).
        let axis = v(0.0, 0.0, 1.0);
        assert!((n.dot(axis) - up / 10.0).abs() < 1e-12 && (b.dot(axis) + 0.5).abs() < 1e-12);
    }
    assert!((runs[0][64].along - 5.0 * PI / 4.0).abs() < 1e-9);
    assert_eq!(one_normal(&runs), None);
    // A twist of a whole turn on top: at most a degree of both together.
    let twisted = on(&[arc], &[], 2.0 * PI, ball(10.0)).unwrap();
    assert_eq!(twisted[0].len(), 513);
}

/// A path lying on one flat face has that face's normal everywhere, whatever it does in it.
#[test]
fn a_flat_face_has_one_normal() {
    let path = [
        line(v(-9.0, 0.0, 0.0), v(-5.0, 0.0, 0.0)),
        line(v(-5.0, 0.0, 0.0), v(-5.0, 7.0, 0.0)),
    ];
    let runs = on(&path, &[1], 0.0, block).unwrap();
    assert_eq!(one_normal(&runs), Some(v(0.0, 0.0, 1.0)));
    assert_eq!(corner_offset(&runs[0][16], &runs[1][0]), Some(0.0));
}

/// Across the block's edge squarely: the corner turns the section onto the next face. The end of
/// the first run is on the edge, where the front face is as near, and still has the top's normal.
#[test]
fn a_square_crossing_of_an_edge_turns_with_the_corner() {
    let path = [
        line(v(-5.0, 1.0, 0.0), v(0.0, 1.0, 0.0)),
        line(v(0.0, 1.0, 0.0), v(0.0, 1.0, -8.0)),
    ];
    let runs = on(&path, &[1], 0.0, block).unwrap();
    assert!(runs[0].iter().all(|s| s.normal == v(0.0, 0.0, 1.0)));
    assert!(runs[1].iter().all(|s| s.normal == v(1.0, 0.0, 0.0)));
    assert!(corner_offset(&runs[0][16], &runs[1][0]).unwrap().abs() < 1e-15);
}

/// Across the edge at 45 degrees to it. Directions (1, 1, 0)/√2 then (0, 1, -1)/√2, 60 degrees
/// apart, about (-1, 1, 1)/√3. Turned by 60 degrees about that, the top's normal (0, 0, 1) goes to
/// (Rodrigues, with cos = 1/2, sin = √3/2, k·n = 1/√3 and k×n = (1, 1, 0)/√3)
/// n/2 + (1, 1, 0)/2 + k/(2√3) = (1/3, 2/3, 2/3). From the front's normal (1, 0, 0) that is
/// acos(1/3) = 70.53 degrees about the direction of travel.
#[test]
fn a_slanted_crossing_of_an_edge_is_refused() {
    let path = [
        line(v(-5.0, 0.0, 0.0), v(0.0, 5.0, 0.0)),
        line(v(0.0, 5.0, 0.0), v(0.0, 9.0, -4.0)),
    ];
    let NormalsRefused::Slant { at, angle } = refusal(on(&path, &[1], 0.0, block)) else {
        panic!("a slant")
    };
    assert!(at.dist(v(0.0, 5.0, 0.0)) < 1e-12);
    assert!(
        (angle.abs().to_degrees() - 70.528_779_365_509_3).abs() < 1e-9,
        "{angle}"
    );
}

/// Along the block's edge either face's normal would do; with one face alone it is that one's.
#[test]
fn a_path_along_an_edge_needs_one_face() {
    let path = [line(v(0.0, 0.0, 0.0), v(0.0, 6.0, 0.0))];
    assert!(matches!(
        refusal(on(&path, &[], 0.0, block)),
        NormalsRefused::AlongEdge { .. }
    ));
    let runs = on(&path, &[], 0.0, |p, r| block(p, r)[..1].to_vec()).unwrap();
    assert_eq!(one_normal(&runs), Some(v(0.0, 0.0, 1.0)));
}

/// A path off the end of the faces is refused with its furthest point: 3 past the top's edge.
#[test]
fn a_path_off_the_faces_is_refused_with_its_furthest_point() {
    let path = [line(v(-5.0, 1.0, 0.0), v(3.0, 1.0, 0.0))];
    let NormalsRefused::Off { at, distance } = refusal(on(&path, &[], 0.0, block)) else {
        panic!("off the faces")
    };
    assert_eq!((at, distance), (v(3.0, 1.0, 0.0), 3.0));
    // Raised within the reach it is on them, further than it, it is not.
    let raised = |h: f64| [line(v(-5.0, 1.0, h), v(-1.0, 1.0, h))];
    assert!(on(&raised(0.009), &[], 0.0, block).is_ok());
    assert!(matches!(
        refusal(on(&raised(0.011), &[], 0.0, block)),
        NormalsRefused::Off { distance, .. } if distance == 0.011
    ));
    // No face at all.
    assert!(matches!(
        refusal(on(&raised(0.0), &[], 0.0, |_, _| Vec::new())),
        NormalsRefused::Off { distance, .. } if distance == f64::INFINITY
    ));
}

/// The normal jumps by 30 degrees half way along a straight line.
#[test]
fn a_jump_of_the_normal_without_a_corner_is_refused() {
    let tilted = v(0.0, 0.5, 0.75f64.sqrt());
    let path = [line(v(0.0, 0.0, 0.0), v(7.0, 0.0, 0.0))];
    let NormalsRefused::Jump { at, angle } = refusal(on(&path, &[], 0.0, |p, r| {
        let across = (p.x - 3.3).abs() <= r;
        let normal = if p.x < 3.3 { v(0.0, 0.0, 1.0) } else { tilted };
        through(normal, if across { PI / 6.0 } else { 0.0 })
    })) else {
        panic!("a jump")
    };
    assert!((at.x - 3.3).abs() < 1e-5 && (angle.to_degrees() - 30.0).abs() < 1e-9);
}

/// A normal turning about a straight path by 90 degrees within 0.5 of its 40: a station a degree
/// there, and no step more than twice the one beside it.
#[test]
fn stations_close_up_where_the_normal_turns_fast() {
    let path = [line(v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0))];
    let turn = |x: f64| ((x - 20.0) / 0.5).clamp(0.0, 1.0) * FRAC_PI_2;
    let runs = on(&path, &[], 0.0, |p, r| {
        let (s, c) = crate::det::sin_cos(turn(p.x));
        through(v(0.0, s, c), turn(p.x + r) - turn(p.x - r))
    })
    .unwrap();
    let at: Vec<f64> = runs[0].iter().map(|s| s.along).collect();
    assert!(
        at.windows(2)
            .all(|w| turn(w[1]) - turn(w[0]) < 1f64.to_radians() + 1e-9)
    );
    let steps: Vec<f64> = at.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        steps
            .windows(2)
            .all(|w| (0.5 - 1e-9..2.0 + 1e-9).contains(&(w[0] / w[1])))
    );
    assert!(at.len() < 200, "{}", at.len());
    assert_eq!(station_at_share(&runs[0], 0.0), Some(0));
    assert_eq!(station_at_share(&runs[0], 1.0), Some(at.len() - 1));
    let mid = station_at_share(&runs[0], 0.25).unwrap();
    assert!((at[mid] - 10.0).abs() <= 1.25);
}

/// A strip about a straight path, turned about it by φ = 0.2 sin²(πx) radians at x: level, and
/// turning no way, at each of the 17 places x = 0, 1, … 16 a run is first asked about, and 0.2
/// (11.46 degrees) over half way between. No two normals r either side of a point are further
/// apart than 2r times the most φ turns, 0.2π a millimetre.
#[test]
fn a_normal_that_swings_between_the_first_stations_is_followed() {
    let path = [line(v(0.0, 0.0, 0.0), v(16.0, 0.0, 0.0))];
    let turned = |x: f64| 0.2 * crate::det::sin_cos(PI * x).0.det_powi(2);
    let runs = on(&path, &[], 0.0, |p, r| {
        let (s, c) = crate::det::sin_cos(turned(p.x));
        through(v(0.0, s, c), 0.4 * PI * r)
    })
    .unwrap();
    assert_eq!(one_normal(&runs), None, "taken for a flat face");
    let stations = &runs[0];
    let most = stations
        .iter()
        .map(|s| s.normal.y)
        .fold(0.0, f64::max)
        .det_asin();
    assert!((most - 0.2).abs() < 1f64.to_radians(), "{most}");
    for w in stations.windows(2) {
        let (a, b) = (turned(w[0].along), turned(w[1].along));
        // The highest between the two too, half way between two levels.
        let top = (w[0].along - 0.5).ceil() + 0.5;
        let swing = if top < w[1].along {
            0.2 - a
        } else {
            (b - a).abs()
        };
        assert!(swing <= 2f64.to_radians(), "{swing} from {}", w[0].along);
    }
}

/// The plane z = 0 without the slot from x = 30.02 to 30.02 + `wide`, straight across the path.
/// A path of 100 mm is first looked over every 0.1 mm, on either side of the slot.
fn slotted(wide: f64) -> impl Fn(Vec3, f64) -> Vec<Foot> {
    move |p, _| {
        let (from, to) = (30.02, 30.02 + wide);
        let side = (p.x - from).abs().min((p.x - to).abs());
        vec![Foot {
            distance: if p.x > from && p.x < to { side } else { 0.0 },
            normal: Some(v(0.0, 0.0, 1.0)),
            beside: f64::INFINITY,
            room: side,
            turn: 0.0,
        }]
    }
}

/// Half way over a slot of 0.06 the path is 0.03 from the face, three times what is allowed; over
/// one of 0.018 it is 0.009, which is allowed.
#[test]
fn a_slot_between_two_checked_points_is_found() {
    let path = [line(v(0.0, 0.0, 0.0), v(100.0, 0.0, 0.0))];
    let NormalsRefused::Off { at, distance } = refusal(on(&path, &[], 0.0, slotted(0.06))) else {
        panic!("a slot")
    };
    assert!(at.x > 30.03 && at.x < 30.07, "{at:?}");
    assert!(distance > 0.01 && distance <= 0.03 + 1e-9, "{distance}");
    let runs = on(&path, &[], 0.0, slotted(0.018)).unwrap();
    assert_eq!(one_normal(&runs), Some(v(0.0, 0.0, 1.0)));
}

/// A path along the very border of a face, where a piece is known only as far as the reach, is
/// followed; one too long for that is refused with a place, not followed for ever.
#[test]
fn a_path_along_a_border_is_followed_up_to_a_length() {
    let rim = |beside: f64| {
        move |p: Vec3, r: f64| {
            let mut feet = through(v(0.0, 0.0, 1.0), 0.0);
            feet[0].distance = p.z.abs();
            feet[0].room = 0.0;
            feet[0].beside = if r > 0.0 { beside } else { 0.0 };
            feet
        }
    };
    let long = |x: f64| [line(v(0.0, 0.0, 0.0), v(x, 0.0, 0.0))];
    assert!(on(&long(40.0), &[], 0.0, rim(f64::INFINITY)).is_ok());
    assert!(matches!(
        refusal(on(&long(1e6), &[], 0.0, rim(f64::INFINITY))),
        NormalsRefused::TooFine { .. }
    ));
    // Where the border is known to run beside it, the length does not matter.
    assert!(on(&long(1e6), &[], 0.0, rim(0.005)).is_ok());
}

/// Repeated and out-of-order lookups on a multi-span path choose the same
/// span and fraction as walking the run, including at a corner or a repeated mark.
#[test]
fn prepared_lengths_keep_each_runs_own_tangent_at_a_joint() {
    let curve = crate::bezier::SpaceBezier::cubic([Vec3::ZERO, Vec3::X, v(1.0, 1.0, 0.0), Vec3::Y])
        .unwrap();
    let path = [
        PathSpan::Bezier(curve),
        line(Vec3::Y, Vec3::Y),
        line(Vec3::Y, v(0.0, 1.0, 1.0)),
    ];
    let along = super::Along::new(&path).unwrap();
    assert_eq!(along.curves.iter().flatten().count(), 1);
    let joint = curve.length().unwrap();
    for share in [1.0, 0.25, 0.0, 0.4, 0.25] {
        let at = share * joint;
        assert_eq!(along.at(&(0..3), at), curve.along(at / joint));
    }
    assert_eq!(along.at(&(2..3), joint), Some((Vec3::Y, Vec3::Z)));
    assert_eq!(along.at(&(0..3), along.total()), path[2].along(1.0));
}

/// The most a span's direction turns, by its control polygon: none for a straight one, at least
/// the quarter turn a circle's quarter makes, and less over a shorter stretch of it.
#[test]
fn what_a_free_form_span_turns_is_bounded_over_a_stretch() {
    let h = |x: f64, y: f64, w: f64| crate::bezier::HPoint::weighted(v(x, y, 0.0), w);
    let quarter = crate::bezier::SpaceBezier::new(&[
        h(10.0, 0.0, 1.0),
        h(10.0, 10.0, 0.5f64.sqrt()),
        h(0.0, 10.0, 1.0),
    ])
    .unwrap();
    let path = [
        PathSpan::Bezier(quarter),
        line(v(0.0, 10.0, 0.0), v(-5.0, 10.0, 0.0)),
    ];
    let along = super::Along::new(&path).unwrap();
    let round = 5.0 * PI;
    let whole = along.turned(0.0, round);
    assert!((FRAC_PI_2..2.0 * FRAC_PI_2).contains(&whole), "{whole}");
    for from in [0.0, 3.3, 11.0] {
        let turned = along.turned(from, from + 2.0);
        // 2 of a radius of 10 is 0.2 radians; the pieces it reaches into are up to 1.2 long.
        assert!((0.2..0.8).contains(&turned), "{turned} from {from}");
    }
    assert_eq!(along.turned(round + 1.0, round + 2.0), 0.0);
    // Over the joint, what two segments that run on smoothly may be apart there.
    assert!(along.turned(round + 1.0, round + 2.0) < along.turned(round - 1e-6, round + 1e-6));
}

/// A plane half way round a quarter of the ball's equator is carried back by that eighth of a
/// turn about the ball's axis, between two stations too.
#[test]
fn a_plane_along_the_path_goes_back_to_its_start() {
    let arc = PathSpan::Arc {
        a: v(10.0, 0.0, 0.0),
        center: v(0.0, 0.0, 0.0),
        axis: v(0.0, 0.0, 1.0),
        angle: FRAC_PI_2,
    };
    let runs = on(&[arc], &[], 0.0, ball(10.0)).unwrap();
    for turn in [PI / 4.0, 0.777] {
        let (s, c) = crate::det::sin_cos(turn);
        // The radius there and the axis, about a point 2 out from the path and 1 up.
        let here = Plane {
            origin: v(12.0 * c, 12.0 * s, 1.0),
            x: v(c, s, 0.0),
            y: v(0.0, 0.0, 1.0),
        };
        let start = plane_at_start(&here, 10.0 * turn, &runs).unwrap();
        assert!(start.origin.dist(v(12.0, 0.0, 1.0)) < 1e-8, "{start:?}");
        assert!(start.x.dist(v(1.0, 0.0, 0.0)) < 1e-9 && start.y.dist(v(0.0, 0.0, 1.0)) < 1e-9);
    }
}

/// Nothing to follow, and numbers that are not finite.
#[test]
fn hostile_paths_are_refused() {
    let p = v(1.0, 0.0, 0.0);
    let up = |_: Vec3, _: f64| through(v(0.0, 0.0, 1.0), 0.0);
    for path in [
        vec![],
        vec![line(p, p)],
        vec![line(p, v(f64::NAN, 0.0, 0.0))],
        vec![line(p, v(f64::INFINITY, 0.0, 0.0))],
    ] {
        assert_eq!(refusal(on(&path, &[], 0.0, up)), NormalsRefused::Path);
    }
    let path = [line(p, v(5.0, 0.0, 0.0))];
    assert_eq!(refusal(on(&path, &[], f64::NAN, up)), NormalsRefused::Path);
    let bad = |n: Option<Vec3>, distance: f64| {
        on(&path, &[], 0.0, move |_, _| {
            vec![Foot {
                distance,
                normal: n,
                beside: f64::INFINITY,
                room: f64::INFINITY,
                turn: 0.0,
            }]
        })
    };
    assert!(matches!(
        refusal(bad(None, 0.0)),
        NormalsRefused::NoNormal { .. }
    ));
    // A normal along the path, and one that is no number.
    assert!(matches!(
        refusal(bad(Some(p), 0.0)),
        NormalsRefused::NoNormal { .. }
    ));
    assert!(matches!(
        refusal(bad(Some(v(f64::NAN, 0.0, 1.0)), 0.0)),
        NormalsRefused::NoNormal { .. }
    ));
    assert!(matches!(
        refusal(bad(Some(p), f64::NAN)),
        NormalsRefused::Off { .. }
    ));
}
