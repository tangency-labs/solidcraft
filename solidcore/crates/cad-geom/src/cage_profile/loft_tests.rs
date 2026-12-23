//! Expected controls, counts, volumes and points on the surface are worked out by hand in each
//! test.
use super::tests::{open_edges, volume};
use super::*;

pub(super) fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

pub(super) fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// The sides of the polygon through `corners`, one path each.
fn sides(corners: &[Vec3]) -> Vec<Vec<Vec3>> {
    Ring::new(corners.to_vec())
        .edges()
        .map(|(a, b)| vec![*a, *b])
        .collect()
}

/// The rectangle `width` by `depth` about the Z axis at height `z`, from its corner at -x, -y
/// anticlockwise about +Z.
fn rectangle(width: f64, depth: f64, z: f64) -> Vec<Vec<Vec3>> {
    let (x, y) = (0.5 * width, 0.5 * depth);
    sides(&[v(-x, -y, z), v(x, -y, z), v(x, y, z), v(-x, y, z)])
}

pub(super) fn square(side: f64, z: f64) -> Vec<Vec<Vec3>> {
    rectangle(side, side, z)
}

/// The circle of radius `radius` about the Z axis at height `z` as one closed polyline of 256
/// equal chords, from its point at `start` degrees, anticlockwise about +Z.
pub(super) fn circle(radius: f64, z: f64, start: f64) -> Vec<Vec<Vec3>> {
    let point = |step: u32| {
        let angle = start + f64::from(step % 256) * 360.0 / 256.0;
        let (sin, cos) = det::sin_cos(angle.to_radians());
        v(radius * cos, radius * sin, z)
    };
    vec![(0..=256).map(point).collect()]
}

/// Each section's paths as polylines the chain runs along forward.
pub(super) fn paths(sections: &[Vec<Vec<Vec3>>]) -> Vec<Vec<Path<'_>>> {
    fn polyline(points: &[Vec3]) -> Path<'_> {
        Path {
            points,
            pieces: &[],
            tolerance: 0.0,
            forward: true,
        }
    }
    let mut out = Vec::new();
    for section in sections {
        out.push(section.iter().map(|points| polyline(points)).collect());
    }
    out
}

/// A loft with corners above 30 degrees.
pub(super) fn loft(segments: usize, layers: usize, caps: bool) -> Loft {
    Loft {
        segments,
        layers,
        corner_angle: 30.0,
        caps,
    }
}

fn through(sections: &[Vec<Vec<Vec3>>], loft: &Loft) -> Result<ProfileCage, LoftRefused> {
    lofted(&paths(sections), loft)
}

/// The point on the surface of every vertex of `cage`, weighed from the cage's own quads and
/// sharp edges.
pub(super) fn limit_points(cage: &ProfileCage) -> Vec<Vec3> {
    let count = cage.points.len();
    let stencils = limit::stencils(count, &cage.faces, &cage.creases, &cage.corners);
    limit::limits(&cage.points, &stencils.unwrap())
}

#[test]
fn two_equal_sections_are_the_extrusion_of_one_of_them() {
    // Two sections lie one gap apart: the rings are straight blends of the two, and points
    // equally spaced on a line are their own controls along it, as the rings of an extrusion.
    let extrusion = Extrusion {
        distance: 30.0,
        symmetric: false,
        segments: 14,
        layers: 3,
        corner_angle: 30.0,
        caps: true,
    };
    let base = rectangle(40.0, 30.0, 0.0);
    let extruded = extruded(&paths(std::slice::from_ref(&base))[0], None, &extrusion).unwrap();
    let lofted = through(&[base, rectangle(40.0, 30.0, 30.0)], &loft(14, 3, true)).unwrap();
    assert_eq!(lofted.around, 14);
    assert_eq!(lofted.points.len(), extruded.points.len());
    for (a, b) in lofted.points.iter().zip(&extruded.points) {
        assert!(near(*a, *b), "{a:?} {b:?}");
    }
    assert_eq!(
        (&lofted.faces, &lofted.creases, &lofted.corners),
        (&extruded.faces, &extruded.creases, &extruded.corners)
    );
}

#[test]
fn a_frustum_of_two_squares_has_the_frustum_for_its_cage() {
    // Straight sides keep their controls on the outline, and the rings between two sections are
    // straight blends 10 mm apart: the cage is the frustum, h / 3 (A + a + sqrt(A a)) =
    // 10 (1600 + 400 + 800).
    let sections = [square(40.0, 0.0), square(20.0, 30.0)];
    let cage = through(&sections, &loft(8, 3, true)).unwrap();
    assert_eq!(open_edges(&cage), 0);
    assert!((volume(&cage) - 28_000.0).abs() < 1e-9, "{}", volume(&cage));
    // Four rings of eight; the corner columns over three layers and two rims of eight.
    assert_eq!(cage.creases.len(), 4 * 3 + 2 * 8);
    // The second ring lies a third of the way up, its corner a third of the way in.
    assert!(near(cage.points[8], v(-50.0 / 3.0, -50.0 / 3.0, 10.0)));
    assert!(near(cage.points[9], v(0.0, -50.0 / 3.0, 10.0)));
    // Closed ends take an even number of segments around: seven are raised to eight, with the
    // same cage.
    let odd = through(&sections, &loft(7, 3, true)).unwrap();
    assert_eq!((odd.around, &odd.points), (8, &cage.points));
}

#[test]
fn every_section_takes_the_same_segments_between_its_corners() {
    // A 40 by 20 rectangle has sides of a third and a sixth of its outline, a 20 by 40 one of a
    // sixth and a third; paired corner to corner without a twist they share out twelve segments
    // by the sums, a half each side: three each. Alone the first would take 4, 2, 4, 2.
    let sections = [rectangle(40.0, 20.0, 0.0), rectangle(20.0, 40.0, 30.0)];
    let cage = through(&sections, &loft(12, 2, false)).unwrap();
    let bottom = [-20.0, -20.0 + 40.0 / 3.0, -20.0 + 80.0 / 3.0, 20.0];
    for (index, x) in bottom.into_iter().enumerate() {
        assert!(near(cage.points[index], v(x, -10.0, 0.0)), "{index}");
    }
    let top = [-10.0, -10.0 + 20.0 / 3.0, -10.0 + 40.0 / 3.0, 10.0];
    for (index, x) in top.into_iter().enumerate() {
        assert!(near(cage.points[24 + index], v(x, -20.0, 30.0)), "{index}");
    }
    // The right side: three steps up from (20, -10) on the first, from (10, -20) on the last.
    assert!(near(cage.points[4], v(20.0, -10.0 + 20.0 / 3.0, 0.0)));
    assert!(near(cage.points[28], v(10.0, -20.0 + 40.0 / 3.0, 30.0)));
}

#[test]
fn the_surface_passes_through_each_section_along_the_natural_spline_between_them() {
    // Circles of radius 10, 6 and 10 at heights 0, 10 and 20, eight stations on the vertices of
    // each 256-gon. The natural spline through 10, 6, 10 with knots 10 apart: 40 m = 6 (0.4 +
    // 0.4), m = 0.12; half way into the first gap 8 - 0.375 x 0.12 x 100 / 6 = 7.25. The
    // heights are linear data, which the spline keeps: 5 there. Two rings to a gap.
    let sections = [
        circle(10.0, 0.0, 0.0),
        circle(6.0, 10.0, 0.0),
        circle(10.0, 20.0, 0.0),
    ];
    let cage = through(&sections, &loft(8, 4, false)).unwrap();
    assert_eq!(cage.points.len(), 5 * 8);
    let on = limit_points(&cage);
    let rings = [
        (0, 10.0, 0.0),
        (1, 7.25, 5.0),
        (2, 6.0, 10.0),
        (3, 7.25, 15.0),
        (4, 10.0, 20.0),
    ];
    for (ring, radius, z) in rings {
        for station in 0..8 {
            let (sin, cos) = det::sin_cos(f64::from(station) * std::f64::consts::FRAC_PI_4);
            let want = v(radius * cos, radius * sin, z);
            let got = on[ring * 8 + station as usize];
            assert!(
                near(got, want),
                "ring {ring} station {station}: {got:?} {want:?}"
            );
        }
    }
    // Radii 10, 8, 6 are linear data too: 9 half way into the first gap.
    let sections = [
        circle(10.0, 0.0, 0.0),
        circle(8.0, 10.0, 0.0),
        circle(6.0, 20.0, 0.0),
    ];
    let on = limit_points(&through(&sections, &loft(8, 4, false)).unwrap());
    assert!(near(on[8], v(9.0, 0.0, 5.0)), "{:?}", on[8]);
}

#[test]
fn rings_are_shared_out_by_distance_and_corner_columns_follow_the_spline_as_creases() {
    // Squares of 40, 30 and 20 at heights 0, 10 and 30: gaps of 10 and 20 share six segments
    // as 2 and 4 (from 1, 1: widths 10 and 20, then 10 and 10 with the longer gap first, then
    // 10 and 6.7, then 5 and 6.7). The rings lie at 0, 5, 10, 15, 20, 25 and 30, the second
    // section on ring 2. The second square's first side is drawn as eight short lines: the
    // middle of a section weighs each side by its length, so it stays on the Z axis. Weighed
    // alike, the eleven sides would put it 105 / 11 = 9.5 mm off the axis, and the spline
    // through the sections would take gaps of 13.8 and 22.2.
    let mut middle = square(30.0, 10.0);
    middle[0] = (0..=8)
        .map(|step| v(-15.0 + 30.0 * f64::from(step) / 8.0, -15.0, 10.0))
        .collect();
    let sections = [square(40.0, 0.0), middle, square(20.0, 30.0)];
    let cage = through(&sections, &loft(8, 6, false)).unwrap();
    assert_eq!(cage.points.len(), 7 * 8);
    let on = limit_points(&cage);
    // Each section's ring passes through its stations: the corners and the middles of the sides
    // from the corner at -x, -y on.
    let stations = |side: f64, z: f64| {
        let h = 0.5 * side;
        let corners = [
            (-h, -h),
            (0.0, -h),
            (h, -h),
            (h, 0.0),
            (h, h),
            (0.0, h),
            (-h, h),
            (-h, 0.0),
        ];
        corners.map(|(x, y)| v(x, y, z))
    };
    for (ring, side, z) in [(0, 40.0, 0.0), (2, 30.0, 10.0), (6, 20.0, 30.0)] {
        for (station, want) in stations(side, z).into_iter().enumerate() {
            let got = on[ring * 8 + station];
            assert!(near(got, want), "ring {ring} station {station}: {got:?}");
        }
    }
    for (ring, z) in [(1, 5.0), (3, 15.0), (4, 20.0), (5, 25.0)] {
        assert!((on[ring * 8].z - z).abs() < 1e-9, "ring {ring}");
    }
    // A corner's x runs -20, -15, -10 at 0, 10, 30: 60 m = 6 (5 / 20 - 5 / 10), m = -0.025;
    // half way into the first gap -17.5 + 0.375 x 0.025 x 100 / 6 = -17.34375. Along the crease
    // the surface follows that curve.
    assert!(near(on[8], v(-17.343_75, -17.343_75, 5.0)), "{:?}", on[8]);
}

#[test]
fn a_section_without_corners_starts_where_it_lies_nearest_to_the_one_before() {
    // The second circle is drawn from (0, 10), a quarter turn on. Three quarters of the way
    // round from there, 192 of 256 places, it lies on the first's start: every ring is the first
    // one moved up.
    let sections = [circle(10.0, 0.0, 0.0), circle(10.0, 20.0, 90.0)];
    let cage = through(&sections, &loft(8, 2, false)).unwrap();
    for index in 0..8 {
        let moved = cage.points[index] + v(0.0, 0.0, 20.0);
        assert!(near(cage.points[16 + index], moved), "{index}");
    }
    assert!(cage.points[16].x > 10.0 && cage.points[16].y.abs() < 1e-9);
}

#[test]
fn corners_pair_with_the_corners_of_the_section_before() {
    // The second square is drawn from its corner at +x, +y: its third corner lies on the
    // first's start, and the loft starts it there.
    let first = square(40.0, 0.0);
    let second = sides(&[
        v(20.0, 20.0, 20.0),
        v(-20.0, 20.0, 20.0),
        v(-20.0, -20.0, 20.0),
        v(20.0, -20.0, 20.0),
    ]);
    let cage = through(&[first, second], &loft(8, 2, false)).unwrap();
    assert!(near(cage.points[0], v(-20.0, -20.0, 0.0)));
    assert!(near(cage.points[16], v(-20.0, -20.0, 20.0)));
    assert!(near(cage.points[18], v(20.0, -20.0, 20.0)));
}

#[test]
fn sections_drawn_either_way_round_and_in_either_order_close_and_face_outward() {
    let clockwise = |side: f64, z: f64| {
        let h = 0.5 * side;
        sides(&[v(-h, -h, z), v(-h, h, z), v(h, h, z), v(h, -h, z)])
    };
    for sections in [
        [clockwise(40.0, 0.0), clockwise(20.0, 30.0)],
        [square(20.0, 30.0), square(40.0, 0.0)],
        [clockwise(20.0, 30.0), square(40.0, 0.0)],
    ] {
        let cage = through(&sections, &loft(8, 3, true)).unwrap();
        assert_eq!(open_edges(&cage), 0);
        assert!((volume(&cage) - 28_000.0).abs() < 1e-9, "{}", volume(&cage));
        // Open ends leave the two rims of eight open.
        let open = through(&sections, &loft(8, 3, false)).unwrap();
        assert_eq!(open_edges(&open), 2 * 8);
    }
}

#[test]
fn each_end_is_closed_flat_in_its_own_plane() {
    // The top square turned 20 degrees about the X axis: its plane through (0, 0, 30) has the
    // normal (0, -sin 20, cos 20).
    let (sin, cos) = det::sin_cos(20f64.to_radians());
    let tilted: Vec<Vec3> = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)]
        .map(|(x, y)| v(x, y * cos, 30.0 + y * sin))
        .to_vec();
    let sections = [square(40.0, 0.0), sides(&tilted)];
    let cage = through(&sections, &loft(8, 3, true)).unwrap();
    assert_eq!(open_edges(&cage), 0);
    let normal = v(0.0, -sin, cos);
    // Four rings of eight, then as many controls inside each end.
    let inside = (cage.points.len() - 4 * 8) / 2;
    assert!(inside > 0);
    let mut first = (0..8).chain(32..32 + inside);
    let mut last = (24..32).chain(32 + inside..cage.points.len());
    assert!(first.all(|index| cage.points[index].z.abs() < 1e-9));
    let off = |index: usize| (cage.points[index] - v(0.0, 0.0, 30.0)).dot(normal).abs();
    assert!(last.all(|index| off(index) < 1e-9));
}

#[test]
fn a_loft_that_turns_back_at_a_section_is_refused_and_one_that_turns_is_not() {
    let refused = |sections: &[Vec<Vec<Vec3>>], loft: &Loft| through(sections, loft).unwrap_err();
    // Equal squares at heights 0, 10 and 5. The natural spline through 0, 10 and 5 with knots
    // 10 and 5 apart bends by m at the second: 2 (10 + 5) m = 6 (-5 / 5 - 10 / 10), m = -0.4.
    // It arrives there with 10 / 10 + 10 (2 x -0.4) / 6 = -1/3, downward, at a section that
    // faces upward: from the first towards the third.
    let back = [square(10.0, 0.0), square(10.0, 10.0), square(10.0, 5.0)];
    for loft in [loft(4, 2, false), loft(8, 6, true)] {
        assert_eq!(refused(&back, &loft), LoftRefused::Backward(1));
    }
    // The third below the first, at -5: 2 (10 + 15) m = 6 (-15 / 15 - 10 / 10), m = -0.24, and
    // 1 + 10 (2 x -0.24) / 6 = 0.2, upward at a section that faces downward.
    let beyond = [square(10.0, 0.0), square(10.0, 10.0), square(10.0, -5.0)];
    assert_eq!(
        refused(&beyond, &loft(4, 2, false)),
        LoftRefused::Backward(1)
    );
    // In the order in which the loft passes them the same sections are lofted.
    let in_order = [square(10.0, 0.0), square(10.0, 5.0), square(10.0, 10.0)];
    assert!(through(&in_order, &loft(4, 2, false)).is_ok());
    // A tube bent through a half circle of radius 30 in the XZ plane: five square sections,
    // each square to the circle, 45 degrees apart. The loft turns at every one of them, back
    // at none, and comes down beside where it went up.
    let bent: Vec<_> = [0.0f64, 45.0, 90.0, 135.0, 180.0]
        .iter()
        .map(|degrees| {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let (centre, out) = (v(30.0 - 30.0 * cos, 0.0, 30.0 * sin), v(cos, 0.0, -sin));
            let across = v(0.0, 5.0, 0.0);
            sides(&[
                centre - out * 5.0 - across,
                centre + out * 5.0 - across,
                centre + out * 5.0 + across,
                centre - out * 5.0 + across,
            ])
        })
        .collect();
    let cage = through(&bent, &loft(8, 8, true)).unwrap();
    assert_eq!(open_edges(&cage), 0);
}

#[test]
fn the_loft_runs_through_a_section_along_the_spline_through_the_middles() {
    let middles = |points: &[Vec3]| -> Vec<(Vec3, f64)> {
        points.iter().map(|&point| (point, 0.0)).collect()
    };
    // Heights 0, 10 and 5, far from the origin: the spline bends by m at the second,
    // 2 (10 + 5) m = 6 (-5 / 5 - 10 / 10), m = -0.4, and arrives there with
    // 10 / 10 + 10 (2 x -0.4) / 6 = -1/3.
    let far = v(90_000.0, -90_000.0, 0.0);
    let back = middles(&[far, far + v(0.0, 0.0, 10.0), far + v(0.0, 0.0, 5.0)]);
    let headings = loft::headings(&back, &[10.0, 5.0]);
    assert_eq!(headings.len(), 1);
    assert!(near(headings[0], v(0.0, 0.0, -1.0 / 3.0)), "{headings:?}");
    // Up 10, across 10 and down 10, with the unit ways a, b and c of the three gaps:
    // 40 m1 + 10 m2 = 6 (b - a) and 10 m1 + 40 m2 = 6 (c - b), so 150 m1 =
    // 30 b - 24 a - 6 c = (30, 0, -18). The spline arrives at the second middle with
    // a + 10 (2 m1) / 6 = (2/3, 0, 0.6), and by symmetry at the third with (2/3, 0, -0.6).
    let arch = middles(&[
        v(0.0, 0.0, 0.0),
        v(0.0, 0.0, 10.0),
        v(10.0, 0.0, 10.0),
        v(10.0, 0.0, 0.0),
    ]);
    let headings = loft::headings(&arch, &[10.0, 10.0, 10.0]);
    assert_eq!(headings.len(), 2);
    assert!(near(headings[0], v(2.0 / 3.0, 0.0, 0.6)), "{headings:?}");
    assert!(near(headings[1], v(2.0 / 3.0, 0.0, -0.6)), "{headings:?}");
    // Two sections have no section between them.
    assert!(loft::headings(&arch[..2], &[10.0]).is_empty());
}

#[test]
fn a_loft_that_folds_through_itself_between_two_sections_is_refused() {
    let refused = |sections: &[Vec<Vec<Vec3>>], loft: &Loft| through(sections, loft).unwrap_err();
    // Circles about the Z axis at heights 0, 10, 20 and 30.
    let circles = |radii: [f64; 4]| {
        let ring = |(at, radius): (u32, f64)| circle(radius, 10.0 * f64::from(at), 0.0);
        (0..).zip(radii).map(ring).collect::<Vec<_>>()
    };
    // The natural spline through the radii 10, r, r and 10 with knots 10 apart bends by m at
    // both middle ones: 40 m + 10 m = 6 (0 - (r - 10) / 10), m = 0.012 (10 - r). Half way
    // between them it is r - 100 m / 8 = 1.15 r - 1.5. For r = 6 that is 5.4: a waist. Six
    // segments along the loft put a ring there, through whose stations the surface passes.
    let waist = through(&circles([10.0, 6.0, 6.0, 10.0]), &loft(8, 6, false)).unwrap();
    let on = limit_points(&waist);
    assert!(near(on[3 * 8], v(5.4, 0.0, 15.0)), "{:?}", on[3 * 8]);
    // For r = 1.4 it is 0.11, and for r = 1.2 it is -0.12: the loft has narrowed to nothing
    // and come out inside out, with as many segments along it as one likes. r = 1 is -0.35.
    for layers in [3, 6, 16] {
        let build = |r: f64| through(&circles([10.0, r, r, 10.0]), &loft(8, layers, false));
        assert!(build(1.4).is_ok(), "{layers}");
        assert_eq!(build(1.2).unwrap_err(), LoftRefused::Folded(1), "{layers}");
        assert_eq!(build(1.0).unwrap_err(), LoftRefused::Folded(1), "{layers}");
    }
    // Drawn from 20 and from 40 degrees on, the middle circles start a little off the first
    // one's start (each within 1.5 degrees of the place nearest to the one before), so that no
    // two columns lie exactly against each other where a ring has come out inside out.
    let turned = [
        circle(10.0, 0.0, 0.0),
        circle(1.0, 10.0, 20.0),
        circle(1.0, 20.0, 40.0),
        circle(10.0, 30.0, 0.0),
    ];
    for layers in [3, 6, 16] {
        assert_eq!(
            refused(&turned, &loft(8, layers, false)),
            LoftRefused::Folded(1),
            "{layers}"
        );
    }
    // A section half way between the narrow ones holds the loft open.
    let held = [
        circle(10.0, 0.0, 0.0),
        circle(1.0, 10.0, 0.0),
        circle(1.0, 15.0, 0.0),
        circle(1.0, 20.0, 0.0),
        circle(10.0, 30.0, 0.0),
    ];
    assert!(through(&held, &loft(8, 4, false)).is_ok());
    // Beside an end. The spline through the radii 1, 1 and R bends by m = 6 (R - 1) / 10 / 40
    // at the second and not at the first: between them it is 1 + 100 m (t^3 - t) / 6 =
    // 1 + (R - 1) (t^3 - t) / 4, least at t = 1 / sqrt 3, where t^3 - t = -0.3849:
    // 1 - 0.981 = 0.019 for R = 11.2 and 1 - 1.155 = -0.155 for R = 13.
    let flared = |radius: f64| {
        [
            circle(1.0, 0.0, 0.0),
            circle(1.0, 10.0, 0.0),
            circle(radius, 20.0, 0.0),
        ]
    };
    for layers in [2, 16] {
        assert!(through(&flared(11.2), &loft(8, layers, false)).is_ok());
        assert_eq!(
            refused(&flared(13.0), &loft(8, layers, false)),
            LoftRefused::Folded(0)
        );
        // The same from the wide end: the fold lies beside the last section.
        let narrowing = |radius: f64| {
            [
                circle(radius, 0.0, 0.0),
                circle(1.0, 10.0, 0.0),
                circle(1.0, 20.0, 0.0),
            ]
        };
        assert!(through(&narrowing(11.2), &loft(8, layers, false)).is_ok());
        assert_eq!(
            refused(&narrowing(13.0), &loft(8, layers, false)),
            LoftRefused::Folded(1)
        );
    }
    // Ellipses 10 by 10, a by 10, a by 10 and 10 by 10: only their width along x narrows, to
    // 1.15 a - 1.5 half way between the middle ones. For a = 1 the two long walls pass through
    // each other there, though no side of a ring turns over; for a = 3 they stay 3.9 apart.
    let ellipse = |a: f64, z: f64| {
        let point = |step: u32| {
            let (sin, cos) = det::sin_cos((f64::from(step % 256) * 360.0 / 256.0).to_radians());
            v(a * cos, 10.0 * sin, z)
        };
        vec![(0..=256).map(point).collect::<Vec<_>>()]
    };
    let pinched = |a: f64| {
        [
            ellipse(10.0, 0.0),
            ellipse(a, 10.0),
            ellipse(a, 20.0),
            ellipse(10.0, 30.0),
        ]
    };
    assert!(through(&pinched(3.0), &loft(16, 6, false)).is_ok());
    assert_eq!(
        refused(&pinched(1.0), &loft(16, 6, false)),
        LoftRefused::Folded(1)
    );
    // An arch of four level squares, up 10, across 10 and down 10: the second faces upward and
    // the third downward, so their sides along x point against each other, and half way
    // between them the loft is flat.
    let level = |x: f64, z: f64| {
        sides(&[
            v(x - 2.0, -2.0, z),
            v(x + 2.0, -2.0, z),
            v(x + 2.0, 2.0, z),
            v(x - 2.0, 2.0, z),
        ])
    };
    let arch = [
        level(0.0, 0.0),
        level(0.0, 10.0),
        level(10.0, 10.0),
        level(10.0, 0.0),
    ];
    assert_eq!(refused(&arch, &loft(8, 9, false)), LoftRefused::Folded(1));
}

#[test]
fn a_fold_that_lies_on_a_ring_of_the_cage_is_found() {
    // Two columns over five rings from one section to the next. The first stays on the Z axis,
    // and the controls of the second lie 6, 3, w, 3 and 6 from it along X. On the middle ring
    // the two curves lie (3 + 4 w + 3) / 6 apart: nothing for w = -1.5, and 1/3 for w = -1.
    // They are nearest exactly there, where the spans to either side end, so that no span
    // comes nearer between its ends: with w = -1.5 the span before has the slope
    // -3.75 - 1.5 t + 5.25 t^2, which is nothing at t = 1 and -5/7, and the one after
    // 9 t - 5.25 t^2, nothing at t = 0 and 12/7.
    let columns = |middle: f64| {
        let rings = [6.0, 3.0, middle, 3.0, 6.0]
            .into_iter()
            .zip([0.0, 1.0, 2.0, 3.0, 4.0]);
        rings
            .flat_map(|(way, z)| [v(0.0, 0.0, z), v(way, 0.0, z)])
            .collect::<Vec<_>>()
    };
    assert_eq!(loft::folds(&columns(-1.5), 2, &[4]), Some(0));
    assert_eq!(loft::folds(&columns(-1.0), 2, &[4]), None);
}

#[test]
fn lofts_that_taper_narrow_and_twist_without_folding_are_lofted() {
    // A wing panel: the NACA 2412 section, 41 points a side at cosine spacing with its
    // thickness set off straight up and down and a sharp tail, on planes across Y. The chord
    // runs from 200 to 120 over 400, and on over three and four sections down to a tip of 20.
    let foil = |chord: f64, y: f64| {
        let thick = |x: f64| {
            let (x2, x3, x4) = (x * x, x * x * x, x * x * x * x);
            0.6 * (0.2969 * x.sqrt() - 0.126 * x - 0.3516 * x2 + 0.2843 * x3 - 0.1036 * x4)
        };
        let camber = |x: f64| {
            if x < 0.4 {
                0.02 / 0.16 * (0.8 * x - x * x)
            } else {
                0.02 / 0.36 * (0.2 + 0.8 * x - x * x)
            }
        };
        let at = |step: u32| 0.5 * (1.0 - det::sin_cos(f64::from(step).to_radians() * 4.5).1);
        let upper = (0..=40).rev().map(at).map(|x| (x, camber(x) + thick(x)));
        let lower = (1..=40).map(at).map(|x| (x, camber(x) - thick(x)));
        let points = upper.chain(lower).map(|(x, z)| v(chord * x, y, chord * z));
        vec![points.collect::<Vec<_>>()]
    };
    let wings = [
        vec![foil(200.0, 0.0), foil(120.0, 400.0)],
        vec![foil(200.0, 0.0), foil(150.0, 300.0), foil(60.0, 400.0)],
        vec![
            foil(200.0, 0.0),
            foil(190.0, 200.0),
            foil(100.0, 380.0),
            foil(20.0, 400.0),
        ],
    ];
    for wing in &wings {
        for count in [16, 32] {
            let cage = through(wing, &loft(count, count, true)).unwrap();
            assert_eq!(open_edges(&cage), 0);
        }
    }
    // A fuselage of six formers 96 apart: a circle of radius 20, an ellipse 60 by 70, rounded
    // rectangles 70 by 80 and 66 by 74 with corners of radius 20, an ellipse 40 by 50 and a
    // circle of radius 8. The spline through their half widths 20, 30, 35, 33, 20 and 8 stays
    // between 8 and 36.
    let ellipse = |a: f64, b: f64, z: f64| {
        let point = |step: u32| {
            let (sin, cos) = det::sin_cos((f64::from(step % 256) * 360.0 / 256.0).to_radians());
            v(a * cos, b * sin, z)
        };
        vec![(0..=256).map(point).collect::<Vec<_>>()]
    };
    let rounded = |width: f64, height: f64, z: f64| {
        let (x, y) = (0.5 * width - 20.0, 0.5 * height - 20.0);
        let corners = [(x, y, 0.0), (-x, y, 90.0), (-x, -y, 180.0), (x, -y, 270.0)];
        let mut points = Vec::new();
        for (x, y, from) in corners {
            for step in 0..=32 {
                let angle: f64 = from + f64::from(step) * 90.0 / 32.0;
                let (sin, cos) = det::sin_cos(angle.to_radians());
                points.push(v(x + 20.0 * cos, y + 20.0 * sin, z));
            }
        }
        points.extend(points.first().copied());
        vec![points]
    };
    let formers = [
        ellipse(20.0, 20.0, 0.0),
        ellipse(30.0, 35.0, 96.0),
        rounded(70.0, 80.0, 192.0),
        rounded(66.0, 74.0, 288.0),
        ellipse(20.0, 25.0, 384.0),
        ellipse(8.0, 8.0, 480.0),
    ];
    for (around, along) in [(16, 5), (16, 16), (32, 32)] {
        let cage = through(&formers, &loft(around, along, true)).unwrap();
        assert_eq!(open_edges(&cage), 0);
    }
    // Squares of side 10, each turned 40 degrees on from the one before: every corner pairs
    // with the nearest, and no two columns turn over.
    let turned = |degrees: f64, z: f64| {
        let (sin, cos) = det::sin_cos(degrees.to_radians());
        let (u, w) = (v(5.0 * cos, 5.0 * sin, 0.0), v(-5.0 * sin, 5.0 * cos, 0.0));
        let centre = v(0.0, 0.0, z);
        sides(&[
            centre - u - w,
            centre + u - w,
            centre + u + w,
            centre - u + w,
        ])
    };
    let twisted = [
        turned(0.0, 0.0),
        turned(40.0, 10.0),
        turned(80.0, 20.0),
        turned(120.0, 30.0),
    ];
    assert!(through(&twisted, &loft(8, 12, true)).is_ok());
}

#[test]
fn the_largest_extent_of_points_is_along_the_axis_they_reach_furthest_along() {
    // From 0 to 3 along x, from -4 to 6 along y and from 0 to 2 along z.
    let points = [v(0.0, 0.0, 0.0), v(3.0, -4.0, 1.0), v(1.0, 6.0, 2.0)];
    assert!((largest_extent(&points) - 10.0).abs() < 1e-12);
    assert!(largest_extent(&[]).abs() < 1e-300);
    assert!(largest_extent(&points[..1]).abs() < 1e-300);
}

#[test]
fn what_cannot_be_lofted_is_refused_with_its_reason() {
    let refused = |sections: &[Vec<Vec<Vec3>>], loft: &Loft| through(sections, loft).unwrap_err();
    let two = [square(40.0, 0.0), square(20.0, 30.0)];
    for wrong in [
        loft(2, 3, false),
        loft(257, 3, false),
        loft(8, 0, false),
        loft(8, 65, false),
    ] {
        assert_eq!(refused(&two, &wrong), LoftRefused::Settings);
    }
    let sharp = Loft {
        corner_angle: 0.5,
        ..loft(8, 3, false)
    };
    assert_eq!(refused(&two, &sharp), LoftRefused::Settings);
    assert_eq!(refused(&[], &loft(8, 3, false)), LoftRefused::Sections(0));
    assert_eq!(
        refused(&two[..1], &loft(8, 3, false)),
        LoftRefused::Sections(1)
    );
    let many: Vec<_> = (0..33).map(|step| square(10.0, f64::from(step))).collect();
    assert_eq!(
        refused(&many, &loft(8, 64, false)),
        LoftRefused::Sections(33)
    );
    assert!(through(&many[..32], &loft(8, 64, false)).is_ok());
    // Three sections have two gaps, and one segment along the loft cannot span both.
    let three = [square(40.0, 0.0), square(30.0, 10.0), square(20.0, 30.0)];
    assert_eq!(refused(&three, &loft(8, 1, false)), LoftRefused::Layers(3));
    assert!(through(&three, &loft(8, 2, false)).is_ok());
    // An open section; four corners among three segments.
    let open = vec![square(40.0, 0.0), square(20.0, 30.0)[..3].to_vec()];
    let open_refused = LoftRefused::Section(1, Refused::Open);
    assert_eq!(refused(&open, &loft(8, 3, false)), open_refused);
    // A third section with a corner lifted out of its plane.
    let lifted = sides(&[
        v(-10.0, -10.0, 30.0),
        v(10.0, -10.0, 30.0),
        v(10.0, 10.0, 31.0),
        v(-10.0, 10.0, 30.0),
    ]);
    let warped = [square(40.0, 0.0), square(30.0, 10.0), lifted];
    let not_flat = LoftRefused::Section(2, Refused::NotFlat);
    assert_eq!(refused(&warped, &loft(8, 4, false)), not_flat);
    let crowded = LoftRefused::Section(0, Refused::Corners(4));
    assert_eq!(refused(&two, &loft(3, 3, false)), crowded);
    // A square has four sharp corners and a circle none.
    let mixed = [square(20.0, 0.0), circle(10.0, 20.0, 0.0)];
    let counts = LoftRefused::CornerCounts {
        first: 4,
        section: 1,
        corners: 0,
    };
    assert_eq!(refused(&mixed, &loft(8, 3, false)), counts);
    // Two sections with one middle, and a third section back on the first's middle, between
    // which the loft would turn back at the second.
    let together = [square(40.0, 0.0), square(20.0, 0.0)];
    assert_eq!(
        refused(&together, &loft(8, 3, false)),
        LoftRefused::Coincident(0, 1)
    );
    let back = [square(40.0, 0.0), square(30.0, 10.0), square(20.0, 0.0)];
    assert_eq!(
        refused(&back, &loft(8, 4, false)),
        LoftRefused::Coincident(0, 2)
    );
    // Two neighbours inside the loft at one place.
    let inside = [
        square(40.0, 0.0),
        square(30.0, 10.0),
        square(20.0, 10.0),
        square(10.0, 20.0),
    ];
    assert_eq!(
        refused(&inside, &loft(8, 6, false)),
        LoftRefused::Coincident(1, 2)
    );
    // A square in the plane x = 0 between two across the Z axis lies along the loft.
    let edgewise = sides(&[
        v(0.0, -5.0, 5.0),
        v(0.0, 5.0, 5.0),
        v(0.0, 5.0, 15.0),
        v(0.0, -5.0, 15.0),
    ]);
    let across = [square(40.0, 0.0), edgewise, square(20.0, 20.0)];
    assert_eq!(
        refused(&across, &loft(8, 4, false)),
        LoftRefused::Edgewise(1)
    );
    // The same square turned 86 degrees from across the Z axis still lies along it, and turned
    // 84 degrees it lies across: cos 86 = 0.070 and cos 84 = 0.105 against cos 85 = 0.087.
    let leaning = |degrees: f64| {
        let (sin, cos) = det::sin_cos(degrees.to_radians());
        let corner = |x: f64, y: f64| v(x, y * cos, 10.0 + y * sin);
        sides(&[
            corner(-5.0, -5.0),
            corner(5.0, -5.0),
            corner(5.0, 5.0),
            corner(-5.0, 5.0),
        ])
    };
    let steep = [square(40.0, 0.0), leaning(86.0), square(20.0, 20.0)];
    assert_eq!(
        refused(&steep, &loft(8, 4, false)),
        LoftRefused::Edgewise(1)
    );
    let leant = [square(40.0, 0.0), leaning(84.0), square(20.0, 20.0)];
    assert!(through(&leant, &loft(8, 4, false)).is_ok());
    // A square turned 60 degrees about its side on the X axis: both start on the origin.
    let (sin, cos) = det::sin_cos(60f64.to_radians());
    let hinged = sides(&[
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 0.0),
        v(10.0, 10.0 * cos, 10.0 * sin),
        v(0.0, 10.0 * cos, 10.0 * sin),
    ]);
    let flat = sides(&[
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 0.0),
        v(10.0, 10.0, 0.0),
        v(0.0, 10.0, 0.0),
    ]);
    let touching = [flat, hinged];
    assert_eq!(
        refused(&touching, &loft(8, 2, false)),
        LoftRefused::Touching(0)
    );
    // A circle of radius 10 about the Z axis, and the same circle turned 60 degrees about its
    // tangent y = -10 in the XY plane: both start on (0, -10, 0), where they meet. Their
    // controls there lie apart, each outward from its own middle by 10 (6 / (4 + 2 cos 45) - 1)
    // = 1.08, at 60 degrees to each other: 1.08 apart. The surface passes through the point
    // they share on every ring between them.
    let tangent = |z_turn: bool| {
        let (sin, cos) = det::sin_cos(60f64.to_radians());
        let point = |step: u32| {
            let angle = -90.0 + f64::from(step % 256) * 360.0 / 256.0;
            let (s, c) = det::sin_cos(angle.to_radians());
            if z_turn {
                // In the plane through y = -10 at 60 degrees to XY: middle (0, -5, 8.66).
                v(
                    10.0 * c,
                    -10.0 + (10.0 + 10.0 * s) * cos,
                    (10.0 + 10.0 * s) * sin,
                )
            } else {
                v(10.0 * c, 10.0 * s, 0.0)
            }
        };
        vec![(0..=256).map(point).collect::<Vec<_>>()]
    };
    let meeting = [tangent(false), tangent(true)];
    assert_eq!(
        refused(&meeting, &loft(8, 3, false)),
        LoftRefused::Touching(0)
    );
    // Sections at 0, 1 and 100 with one ring a gap: the middle ring's control along a column
    // is (6 x 1 - 0 - 100) / 4 = -23.5, below the first section.
    let uneven = [
        circle(10.0, 0.0, 0.0),
        circle(10.0, 1.0, 0.0),
        circle(10.0, 100.0, 0.0),
    ];
    assert_eq!(refused(&uneven, &loft(8, 2, false)), LoftRefused::Uneven);
    // An L turns inward at one corner, which one grid cannot close.
    let l_shape = |z: f64| {
        sides(&[
            v(0.0, 0.0, z),
            v(40.0, 0.0, z),
            v(40.0, 10.0, z),
            v(10.0, 10.0, z),
            v(10.0, 30.0, z),
            v(0.0, 30.0, z),
        ])
    };
    let ends = [l_shape(0.0), l_shape(20.0)];
    let inward = LoftRefused::Section(0, Refused::InwardCorner);
    assert_eq!(refused(&ends, &loft(16, 2, true)), inward);
    assert!(through(&ends, &loft(16, 2, false)).is_ok());
    // Only the last section an L: a hexagon of six outward corners closes, the L does not.
    let hexagon = sides(&[
        v(0.0, -5.0, 0.0),
        v(40.0, -5.0, 0.0),
        v(45.0, 10.0, 0.0),
        v(20.0, 35.0, 0.0),
        v(0.0, 35.0, 0.0),
        v(-10.0, 15.0, 0.0),
    ]);
    let last = [hexagon, l_shape(20.0)];
    let inward_last = LoftRefused::Section(1, Refused::InwardCorner);
    assert_eq!(refused(&last, &loft(16, 2, true)), inward_last);
    // Two zigzags of 2200 teeth each take 9677800 of the 10 million distances that are
    // measured to see whether a section meets itself (as for Form Extrude): the second runs
    // out of them.
    let zigzag = |z: f64| {
        let at = |tooth: f64| v(-tooth * 5e-5, tooth * 5e-5, z);
        let mut corners = Vec::new();
        for tooth in 0..2200 {
            corners.push(at(f64::from(tooth)));
            corners.push(at(f64::from(tooth) + 0.5) + v(1.0, 1.0, 0.0));
        }
        corners.extend([at(2200.0), v(-5.0, -5.0, z)]);
        sides(&corners)
    };
    let tangled = [zigzag(0.0), zigzag(10.0)];
    assert_eq!(
        refused(&tangled, &loft(8, 2, false)),
        LoftRefused::Section(1, Refused::Tangled)
    );
}
