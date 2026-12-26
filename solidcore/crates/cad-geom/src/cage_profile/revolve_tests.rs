//! Expected controls, counts and points on the surface are worked out by hand in each test.
use super::tests::{open_edges, volume};
use super::*;
use std::collections::BTreeSet;

/// The point at radius `r` and height `z` in the half-plane of +X beside the Z axis.
fn m(r: f64, z: f64) -> Vec3 {
    Vec3::new(r, 0.0, z)
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// `point` turned right-handed about the Z axis by `degrees`.
fn turned(point: Vec3, degrees: f64) -> Vec3 {
    let (sin, cos) = det::sin_cos(degrees.to_radians());
    Vec3::new(
        point.x * cos - point.y * sin,
        point.x * sin + point.y * cos,
        point.z,
    )
}

/// Each of `paths` as a polyline the chain runs along forward, or backward.
fn polylines(paths: &[Vec<Vec3>], forward: bool) -> Vec<Path<'_>> {
    let polyline = |points| Path {
        points,
        pieces: &[],
        tolerance: 0.0,
        forward,
    };
    paths.iter().map(|path| polyline(path)).collect()
}

/// The sides of the polygon through `corners`, one path each.
fn sides(corners: &[Vec3]) -> Vec<Vec<Vec3>> {
    Ring::new(corners.to_vec())
        .edges()
        .map(|(a, b)| vec![*a, *b])
        .collect()
}

/// The cells beside a pointed tip that Forms take: a lean of 0.005, cells of 0.0025 in a grid
/// deeper than 4 cells, and rings whose spacing doubles.
pub(super) const TIPS: TipCells = TipCells {
    lean: 0.005,
    coarse_depth: 4,
    fine_cell: 0.0025,
    growth: 2.0,
};

/// A turn about the Z axis with corners above 30 degrees, closed ends and any number of quads.
fn about_z(angle: f64, segments: usize, around: usize) -> Turn {
    Turn {
        origin: Vec3::ZERO,
        direction: Vec3::Z,
        angle,
        symmetric: false,
        segments,
        around,
        corner_angle: 30.0,
        caps: true,
        faces: usize::MAX,
        tips: TIPS,
    }
}

/// `paths` turned right-handed about the axis as `turn` gives it.
fn turn(paths: &[Vec<Vec3>], turn: &Turn) -> Result<ProfileCage, Refused> {
    revolved(&polylines(paths, true), None, turn)
}

/// How many controls of `cage` lie on the Z axis, about which every turn here goes: the poles,
/// where the profile meets the axis and the cage closes over it.
fn poles(cage: &ProfileCage) -> usize {
    let on_axis = |point: &&Vec3| point.x * point.x + point.y * point.y < 1e-12;
    cage.points.iter().filter(on_axis).count()
}

/// The point on the surface of every vertex of `cage`.
pub(super) fn limit_points(cage: &ProfileCage) -> Vec<Vec3> {
    let count = cage.points.len();
    let stencils = limit::stencils(count, &cage.faces, &cage.creases, &cage.corners);
    limit::limits(&cage.points, &stencils.unwrap())
}

/// How many edges meet at each vertex.
fn valences(cage: &ProfileCage) -> Vec<usize> {
    let mut edges = BTreeSet::new();
    for face in &cage.faces {
        for (a, b) in Ring::new(face.clone()).edges() {
            edges.insert([*a.min(b), *a.max(b)]);
        }
    }
    let mut valences = vec![0; cage.points.len()];
    for end in edges.into_iter().flatten() {
        valences[end] += 1;
    }
    valences
}

/// A 10 by 20 rectangle from radius 10 to 20 and height 0 to 20, anticlockwise seen with the
/// axis pointing up on the left.
fn rectangle() -> Vec<Vec<Vec3>> {
    sides(&[m(10.0, 0.0), m(20.0, 0.0), m(20.0, 20.0), m(10.0, 20.0)])
}

/// The stations of [`rectangle`] in twelve segments: 60 mm of outline in steps of 5 mm from its
/// first corner, 2, 4, 2 and 4 to a side.
fn rectangle_stations() -> [Vec3; 12] {
    [
        (10.0, 0.0),
        (15.0, 0.0),
        (20.0, 0.0),
        (20.0, 5.0),
        (20.0, 10.0),
        (20.0, 15.0),
        (20.0, 20.0),
        (15.0, 20.0),
        (10.0, 20.0),
        (10.0, 15.0),
        (10.0, 10.0),
        (10.0, 5.0),
    ]
    .map(|(r, z)| m(r, z))
}

/// The point of the half circle of radius 10 about (0, 0, 10) at `degrees` from its lower end
/// on the axis.
fn on_half_circle(degrees: f64) -> Vec3 {
    let (sin, cos) = det::sin_cos(degrees.to_radians());
    m(10.0 * sin, 10.0 - 10.0 * cos)
}

/// That half circle from (0, 0, 0) up to (0, 0, 20) as `chords` equal chords.
fn half_circle(chords: u32) -> Vec<Vec3> {
    (0..=chords)
        .map(|step| on_half_circle(180.0 * f64::from(step) / f64::from(chords)))
        .collect()
}

#[test]
fn a_closed_profile_turned_once_round_is_a_ring_whose_circles_pass_through_its_stations() {
    let paths = rectangle();
    let built = turn(&paths, &about_z(360.0, 12, 16)).unwrap();
    assert_eq!(poles(&built), 0);
    let cage = &built;
    // Sixteen rings of twelve controls and a quad between any two neighbours; the last ring
    // joins the first, so nothing is open.
    assert_eq!(
        (cage.points.len(), cage.faces.len(), cage.around),
        (192, 192, 12)
    );
    assert_eq!(open_edges(cage), 0);
    // The straight sides keep their controls on the outline. Around the axis the two
    // neighbours of a control add up to 2 cos 22.5 degrees of it, so the circle through a
    // station of radius r has its controls at r * 6 / (4 + 2 cos 22.5 degrees) = 1.026034 r.
    let k = 3.0 / (2.0 + det::cos(22.5_f64.to_radians()));
    assert!((k - 1.026_034).abs() < 1e-6);
    let stations = rectangle_stations();
    let surface = limit_points(cage);
    for ring in 0..16 {
        let degrees = 22.5 * ring as f64;
        for (column, station) in stations.iter().enumerate() {
            let control = turned(m(station.x * k, station.z), degrees);
            assert!(
                near(cage.points[ring * 12 + column], control),
                "{ring} {column}"
            );
            // The surface passes through the station turned to this step.
            assert!(near(surface[ring * 12 + column], turned(*station, degrees)));
        }
    }
    // The four corners of the rectangle are four sharp circles of sixteen edges, the last of
    // each from the last ring back to the first; nothing else is sharp, and no control is fixed.
    assert_eq!(cage.creases.len(), 4 * 16);
    for crease in [[0, 12], [2, 14], [6, 18], [8, 20], [180, 0], [186, 6]] {
        assert!(cage.creases.contains(&crease), "{crease:?}");
    }
    assert!(!cage.creases.contains(&[1, 13]));
    assert!(cage.corners.is_empty());
    // The cage is a prism 20 high over the ring between two regular 16-gons whose corners lie
    // at 10 k and 20 k: 8 sin 22.5 degrees (400 - 100) k^2 of area. Its faces point outward.
    let prism = 20.0 * 8.0 * det::sin(22.5_f64.to_radians()) * 300.0 * k * k;
    assert!((volume(cage) - prism).abs() < 1e-8, "{}", volume(cage));
    // Drawn the other way round, and turned the other way, it is the same ring facing outward.
    let mut backward = paths.clone();
    backward.reverse();
    let other = revolved(&polylines(&backward, false), None, &about_z(360.0, 12, 16)).unwrap();
    assert!((volume(&other) - prism).abs() < 1e-8);
    let left = turn(&paths, &about_z(-360.0, 12, 16)).unwrap();
    assert!((volume(&left) - prism).abs() < 1e-8);
    assert!(near(left.points[12], turned(m(10.0 * k, 0.0), -22.5)));
}

#[test]
fn a_half_circle_on_the_axis_closes_at_two_poles_with_a_square_grid_at_each() {
    // 512 chords of 0.35 degrees each: no corner, and sixteen segments end on every 32nd
    // point, 11.25 degrees apart. Both ends lie on the axis.
    let paths = [half_circle(512)];
    let request = about_z(360.0, 16, 16);
    let built = revolved(&polylines(&paths, true), None, &request).unwrap();
    assert_eq!(poles(&built), 2);
    let cage = &built;
    // Four wedges of 2 by 2 quads at each pole reach two stations along the profile, so the
    // rings run from station 2 to station 14: sixteen rings of 13 controls, and at each pole
    // the pole, a node on each of four spokes and one inside each of four wedges.
    assert_eq!(cage.around, 13);
    assert_eq!(cage.points.len(), 16 * 13 + 2 * 9);
    assert_eq!(cage.faces.len(), 16 * 12 + 2 * 16);
    assert_eq!(open_edges(cage), 0);
    assert!(cage.creases.is_empty() && cage.corners.is_empty());
    // A closed surface of quads has twice as many edges as faces, 448: 226 - 448 + 224 = 2, a
    // sphere. Three quads meet at the four corners of the wedges on each rim, and four at every
    // other vertex, the poles among them.
    let valences = valences(cage);
    assert_eq!(valences.iter().sum::<usize>(), 2 * 448);
    assert_eq!(valences.iter().filter(|valence| **valence == 3).count(), 8);
    assert_eq!(
        valences.iter().filter(|valence| **valence == 4).count(),
        218
    );
    assert_eq!((valences[208], valences[217]), (4, 4));
    // The corners of the wedges are the rim's controls at 45, 135, 225 and 315 degrees.
    for ring in [2, 6, 10, 14] {
        assert_eq!((valences[ring * 13], valences[ring * 13 + 12]), (3, 3));
    }
    // The surface passes through every station turned to every step,
    let surface = limit_points(cage);
    for ring in 0..16 {
        for column in 0..13 {
            let station = on_half_circle(11.25 * (column + 2) as f64);
            let expected = turned(station, 22.5 * ring as f64);
            assert!(
                near(surface[ring * 13 + column], expected),
                "{ring} {column}"
            );
        }
    }
    // through both poles,
    assert!(near(surface[208], m(0.0, 0.0)) && near(surface[217], m(0.0, 20.0)));
    // and through the points the nodes of the grids were put on. The node on the first spoke
    // lies on the profile half way to the rim, 11.25 degrees from the pole, at
    // (10 sin 11.25, 0, 10 - 10 cos 11.25) = (1.950903, 0, 0.192147).
    assert!(surface[209].dist(Vec3::new(1.950_903, 0.0, 0.192_147)) < 1e-6);
    assert!(near(surface[209], on_half_circle(11.25)));
    assert!(near(surface[211], turned(on_half_circle(11.25), 90.0)));
    // The node inside the first wedge lies sqrt(1/4 + 1/4 - 1/16) = 0.661438 of the way to the
    // rim, 14.88 degrees from the pole, turned by 45 degrees. Between two of the profile's
    // points it is on a chord, at most 10 (1 - cos(180 / 1024 degrees)) = 0.00005 inside.
    let inside = turned(on_half_circle(22.5 * 0.4375_f64.sqrt()), 45.0);
    assert!(surface[210].dist(inside) < 1e-4, "{:?}", surface[210]);
    for (vertex, point) in surface.iter().enumerate() {
        let off = point.dist(m(0.0, 10.0)) - 10.0;
        assert!((-1e-4..1e-9).contains(&off), "{vertex} {off}");
    }
    // Faces point outward, whichever way the half circle is drawn and turned.
    let ball = volume(cage);
    assert!(ball > 4000.0, "{ball}");
    let down = revolved(&polylines(&paths, false), None, &request).unwrap();
    assert!((volume(&down) - ball).abs() < 1e-6);
    let left = turn(&paths, &about_z(-360.0, 16, 16)).unwrap();
    assert!((volume(&left) - ball).abs() < 1e-6);
    // Segments around the axis are raised to a multiple of eight, so that the wedges divide
    // the rim evenly.
    assert_eq!(
        turn(&paths, &about_z(360.0, 16, 10)).unwrap().points.len(),
        16 * 13 + 2 * 9
    );
}

#[test]
fn a_closed_profile_with_a_side_on_the_axis_turns_like_the_rest_of_it() {
    // The half disc: the half circle and its diameter on the axis, which is left out.
    let arc = half_circle(512);
    let disc = [arc.clone(), vec![m(0.0, 20.0), m(0.0, 0.0)]];
    let closed = turn(&disc, &about_z(360.0, 16, 16)).unwrap();
    let open = turn(std::slice::from_ref(&arc), &about_z(360.0, 16, 16)).unwrap();
    let same = |cage: &ProfileCage| {
        let points = cage.points.iter().zip(&open.points);
        cage.points.len() == open.points.len()
            && cage.faces == open.faces
            && points.into_iter().all(|(a, b)| a.dist(*b) < 1e-12)
    };
    assert_eq!(poles(&closed), 2);
    assert!(same(&closed));
    // So does an open profile that runs along the axis before it leaves it: the half circle
    // after a line up the axis from 5 below its lower end.
    let stem = [vec![m(0.0, -5.0), m(0.0, 0.0)], arc];
    assert!(same(&turn(&stem, &about_z(360.0, 16, 16)).unwrap()));
    // A partial turn of the half disc has no ends to close: its two ends meet on the axis.
    assert_eq!(
        turn(&disc, &about_z(90.0, 16, 16)).map(|built| poles(&built)),
        Err(Refused::PoleCaps)
    );
    let mut sheet = about_z(90.0, 16, 16);
    sheet.caps = false;
    assert_eq!(turn(&disc, &sheet).map(|built| poles(&built)), Ok(2));
}

#[test]
fn a_partial_turn_of_a_closed_profile_keeps_its_end_rings_in_their_planes_and_closes_them() {
    let paths = rectangle();
    let mut quarter = about_z(90.0, 12, 4);
    quarter.symmetric = true;
    let built = turn(&paths, &quarter).unwrap();
    assert_eq!(poles(&built), 0);
    let cage = &built;
    // Five rings of twelve at -45, -22.5, 0, 22.5 and 45 degrees. Each end is the grid of an
    // extrusion's end on the rectangle's ring of 2, 4, 2 and 4 segments: 2 by 4 quads with
    // three controls inside.
    assert_eq!(cage.points.len(), 5 * 12 + 2 * 3);
    assert_eq!(cage.faces.len(), 4 * 12 + 2 * 8);
    assert_eq!(open_edges(cage), 0);
    // Four sharp columns over four steps and two rims of twelve edges.
    assert_eq!(cage.creases.len(), 4 * 4 + 2 * 12);
    assert!(cage.creases.contains(&[0, 1]) && cage.creases.contains(&[59, 48]));
    assert!(cage.corners.is_empty());
    // The first and the last ring are the profile's own controls, which on straight sides are
    // its stations, turned into the two end planes. The far corner (20, 0, 20) at 45 degrees
    // is (14.142136, 14.142136, 20).
    let stations = rectangle_stations();
    let surface = limit_points(cage);
    for (column, station) in stations.iter().enumerate() {
        assert!(near(cage.points[column], turned(*station, -45.0)));
        assert!(near(cage.points[48 + column], turned(*station, 45.0)));
        for ring in 0..5 {
            let expected = turned(*station, -45.0 + 22.5 * ring as f64);
            assert!(
                near(surface[ring * 12 + column], expected),
                "{ring} {column}"
            );
        }
    }
    assert!(cage.points[54].dist(Vec3::new(14.142_136, 14.142_136, 20.0)) < 1e-6);
    // The controls inside each end lie in its plane, on the middle line of the rectangle.
    for (first, degrees) in [(60, -45.0), (63, 45.0)] {
        for z in [5.0, 10.0, 15.0] {
            let inside = turned(m(15.0, z), degrees);
            assert!(
                cage.points[first..first + 3]
                    .iter()
                    .any(|point| near(*point, inside))
            );
        }
    }
    // Seen along the axis the cage is the ring between two rows of five controls, c0 to c4
    // times 10 and times 20, where c is the row through the unit circle at the five steps with
    // its ends on it. By symmetry c2 = (a, 0) and c1, c3 = (b, -e), (b, e), and the three
    // stations between the ends give
    //   cos 45 + 4 b + a = 6 cos 22.5,  2 b + 4 a = 6,  4 e + sin 45 = 6 sin 22.5,
    // so a = (12 + cos 45 - 6 cos 22.5) / 7 = 1.023404, b = 3 - 2 a and e = 0.397248. The area
    // between the rows is (400 - 100) / 2 times the sum of c[j] x c[j + 1], which is
    // 2 (sin 45 (b - e) + a e) = 1.599314, and the cage is 20 high: 4797.941.
    let (sin, cos) = det::sin_cos(22.5_f64.to_radians());
    let half = 0.5_f64.sqrt();
    let a = (12.0 + half - 6.0 * cos) / 7.0;
    let (b, e) = (3.0 - 2.0 * a, (6.0 * sin - half) / 4.0);
    let prism = 20.0 * 150.0 * 2.0 * (half * (b - e) + a * e);
    assert!((prism - 4797.941).abs() < 1e-3, "{prism}");
    assert!((volume(cage) - prism).abs() < 1e-8, "{}", volume(cage));
    assert!(near(cage.points[24], m(10.0 * a, 0.0)));
    // Turned the other way, the same solid faces outward as well.
    quarter.angle = -90.0;
    let left = turn(&paths, &quarter).unwrap();
    assert!((volume(&left) - prism).abs() < 1e-8);
    assert_eq!(open_edges(&left), 0);
    // An odd number of segments is raised by one for closed ends, and kept without them.
    quarter.segments = 11;
    assert_eq!(turn(&paths, &quarter).unwrap().around, 12);
    quarter.caps = false;
    let open = turn(&paths, &quarter).unwrap();
    assert_eq!((open.around, open_edges(&open)), (11, 2 * 11));
}

#[test]
fn a_partial_turn_of_an_open_profile_is_a_sheet_with_fixed_corners() {
    // A line of 20 at radius 10 in two segments, half way round in four steps: five rings of
    // three controls and eight quads.
    let paths = [vec![m(10.0, 0.0), m(10.0, 20.0)]];
    let built = turn(&paths, &about_z(180.0, 2, 4)).unwrap();
    assert_eq!(poles(&built), 0);
    let cage = &built;
    assert_eq!(
        (cage.points.len(), cage.faces.len(), cage.around),
        (15, 8, 3)
    );
    // Its four corners stay where they are: the ends of the first and of the last ring.
    let corners: BTreeSet<usize> = cage.corners.iter().copied().collect();
    assert_eq!(corners, BTreeSet::from([0, 2, 12, 14]));
    assert!(cage.creases.is_empty());
    // Two edges along each end ring and four along each end of the profile are open.
    assert_eq!(open_edges(cage), 2 * 2 + 2 * 4);
    // The end rings are the line itself and the line half way round,
    for (column, z) in [0.0, 10.0, 20.0].into_iter().enumerate() {
        assert!(near(cage.points[column], m(10.0, z)));
        assert!(near(cage.points[12 + column], Vec3::new(-10.0, 0.0, z)));
    }
    // and the surface passes through the line at every step of 45 degrees, its edges included.
    let surface = limit_points(cage);
    for ring in 0..5 {
        for (column, z) in [0.0, 10.0, 20.0].into_iter().enumerate() {
            let expected = turned(m(10.0, z), 45.0 * ring as f64);
            assert!(
                near(surface[ring * 3 + column], expected),
                "{ring} {column}"
            );
        }
    }
    // Faces point away from the axis, whichever way the line is drawn and turned.
    let faces_out = |cage: &ProfileCage| {
        cage.faces.iter().all(|face| {
            let at: Vec<Vec3> = face.iter().map(|&index| cage.points[index]).collect();
            let centre = (at[0] + at[1] + at[2] + at[3]) * 0.25;
            let away = Vec3::new(centre.x, centre.y, 0.0);
            (at[2] - at[0]).cross(at[3] - at[1]).dot(away) > 0.0
        })
    };
    assert!(faces_out(cage));
    let down = revolved(&polylines(&paths, false), None, &about_z(180.0, 2, 4)).unwrap();
    assert!(faces_out(&down));
    assert!(faces_out(&turn(&paths, &about_z(-180.0, 2, 4)).unwrap()));
    // Once round, the sheet has no corners, and its two ends are open circles.
    let sleeve = turn(&paths, &about_z(360.0, 2, 16)).unwrap();
    assert!(sleeve.corners.is_empty());
    assert_eq!(open_edges(&sleeve), 2 * 16);
}

#[test]
fn a_pointed_tip_stays_where_it_is_and_takes_short_cells_and_rings_that_grow() {
    // A cone of radius 10 and height 20: the triangle (0, 20), (10, 0), (0, 0), whose side on
    // the axis is left out. The rest runs anticlockwise with the axis from the foot (0, 0)
    // along the base to the corner (10, 0) and up the slant to the tip.
    let triangle = sides(&[m(0.0, 20.0), m(10.0, 0.0), m(0.0, 0.0)]);
    let built = turn(&triangle, &about_z(360.0, 16, 16)).unwrap();
    assert_eq!(poles(&built), 2);
    let cage = &built;
    // Sixteen segments on a base of 10 and a slant of sqrt 500 = 22.3607 are 5 of 2 and 11 of
    // 2.032789. The slant meets the axis at atan(10 / 20) = 26.57 degrees, so it and its mirror
    // image turn at the tip by 180 - 2 x 26.57 = 126.9 degrees: a pointed tip. At the foot the
    // profile is square to the axis and turns by nothing.
    //
    // The grid at the tip is two cells deep, and a cell may be 0.005 / 0.085 = 0.0588 long. The
    // way from the tip to the next station is as long as 2, 4, 8, 16, 32 and 64 cells with
    // none to five rings whose spacing doubles: 2.032789 / 32 = 0.0635 is too long a cell and
    // 2.032789 / 64 = 0.0317623 the first short enough. Stations are added at 1, 2, 4, 8, 16
    // and 32 cells from the tip; the next station is at 64.
    let slant = 500.0_f64.sqrt();
    let cell = slant / 11.0 / 64.0;
    assert!((cell - 0.031_762_3).abs() < 1e-7);
    // 17 + 6 stations. The foot's rim is station 2 and the tip's is station 20, two cells from
    // the tip: 16 rings of 19 controls and a grid of nine controls at each pole.
    assert_eq!(cage.around, 19);
    assert_eq!(cage.points.len(), 16 * 19 + 2 * 9);
    assert_eq!(cage.faces.len(), 16 * 18 + 2 * 16);
    assert_eq!(open_edges(cage), 0);
    // The corner of the triangle, station 5, is a sharp circle; the tip is fixed, the foot not.
    assert_eq!(cage.creases.len(), 16);
    assert!(cage.creases.contains(&[3, 22]));
    let (foot, tip) = (16 * 19, 16 * 19 + 9);
    assert_eq!(cage.corners, [tip]);
    assert!(near(cage.points[tip], m(0.0, 20.0)));
    // The surface passes through the stations: on the slant at 64, 32, 16, 8, 4 and 2 cells
    // from the tip (stations 15 to 20, the last the rim), and through the node of the grid at
    // one cell.
    let surface = limit_points(cage);
    let from_tip = |cells: f64| {
        let out = cells * cell / slant;
        m(10.0 * out, 20.0 - 20.0 * out)
    };
    for (column, cells) in [
        (13, 64.0),
        (14, 32.0),
        (15, 16.0),
        (16, 8.0),
        (17, 4.0),
        (18, 2.0),
    ] {
        assert!(near(surface[column], from_tip(cells)), "{column}");
    }
    assert!(near(surface[tip + 1], from_tip(1.0)));
    assert!(near(surface[tip], m(0.0, 20.0)) && near(surface[foot], m(0.0, 0.0)));
    // On the base: stations 2, 3 and 4 at radius 4, 6 and 8, and the corner.
    for (column, r) in [(0, 4.0), (1, 6.0), (2, 8.0), (3, 10.0)] {
        assert!(near(surface[column], m(r, 0.0)), "{column}");
    }
    assert!(near(surface[foot + 1], m(2.0, 0.0)));
    // A cone of 100 pi 20 / 3 = 2094.4: the cage faces outward.
    assert!(volume(cage) > 2000.0);
    // With 32 segments around the axis the grid at the tip is four cells deep, the deepest
    // whose cells may be 0.0588 long. The way to the next station is as long as 4, 6, 10, 18,
    // 34 and 66 cells with none to five rings: 2.032789 / 34 = 0.0598 is too long a cell and
    // 2.032789 / 66 = 0.0308 the first short enough. Three stations inside the grid and five
    // rings are added, 17 + 8 = 25 stations. The foot's grid ends at station 4 and the tip's
    // four cells from the tip at station 20: 32 rings of 17 controls and two grids of 9 x 9 -
    // 32 = 49 controls.
    let four = turn(&triangle, &about_z(360.0, 16, 32)).unwrap();
    assert_eq!((four.around, four.points.len()), (17, 32 * 17 + 2 * 49));
    let surface = limit_points(&four);
    let from_tip = |cells: f64| {
        let out = cells * (slant / 11.0 / 66.0) / slant;
        m(10.0 * out, 20.0 - 20.0 * out)
    };
    // The rim at 4 cells is the last control of a ring, the first ring at 6 the one before.
    assert!(near(surface[16], from_tip(4.0)) && near(surface[15], from_tip(6.0)));
    // With 64 segments around the axis the grid at the tip is eight cells deep, and a cell of
    // so deep a grid may be 0.0025 long. The way to the next station is as long as 8, 10, 14,
    // 22, 38, 70, 134, 262, 518 and 1030 cells with none to nine rings: 2.032789 / 518 =
    // 0.0039 is too long a cell and 2.032789 / 1030 = 0.0019736 the first short enough. Seven
    // stations inside the grid and nine rings are added, 17 + 16 = 33 stations. The foot's
    // grid ends at the corner, station 5, and the tip's eight cells from the tip at station
    // 24: 64 rings of 20 controls and two grids of 17 x 17 - 64 = 225 controls.
    let deep = turn(&triangle, &about_z(360.0, 16, 64)).unwrap();
    assert_eq!((deep.around, deep.points.len()), (20, 64 * 20 + 2 * 225));
    let surface = limit_points(&deep);
    let from_tip = |cells: f64| {
        let out = cells * (slant / 11.0 / 1030.0) / slant;
        m(10.0 * out, 20.0 - 20.0 * out)
    };
    // The rim at 8 cells is the last control of a ring, the first ring at 10 the one before.
    assert!(near(surface[19], from_tip(8.0)) && near(surface[18], from_tip(10.0)));
    // With the corner angle above 126.9 degrees the tip is round, and the corner of 116.6
    // degrees at the base is none: no station is added, nothing is sharp and no control fixed.
    let mut round = about_z(360.0, 16, 16);
    round.corner_angle = 130.0;
    let cage = turn(&triangle, &round).unwrap();
    assert_eq!((cage.around, cage.creases.len()), (13, 0));
    assert!(cage.corners.is_empty());
    // Between the two the tip is pointed and the corner is none.
    round.corner_angle = 120.0;
    let cage = turn(&triangle, &round).unwrap();
    assert_eq!((cage.creases.len(), cage.corners.len()), (0, 1));
}

#[test]
fn a_profile_on_the_axis_takes_wedges_of_a_quarter_turn_and_an_even_number_of_segments_each() {
    let counts = |angle: f64, around: usize| about_z(angle, 16, around).wedges();
    // Once round: four wedges, and the next multiple of eight.
    assert_eq!(counts(360.0, 16), (4, 16, 2));
    assert_eq!(counts(-360.0, 10), (4, 16, 2));
    assert_eq!(counts(360.0, 3), (4, 8, 1));
    assert_eq!(counts(360.0, 255), (4, 256, 32));
    // A wedge for each quarter turn or part of one, and two segments to a wedge at the least.
    assert_eq!(counts(90.0, 1), (1, 2, 1));
    assert_eq!(counts(90.0, 7), (1, 8, 4));
    assert_eq!(counts(90.5, 7), (2, 8, 2));
    assert_eq!(counts(180.0, 5), (2, 8, 2));
    assert_eq!(counts(-200.0, 5), (3, 6, 1));
    assert_eq!(counts(271.0, 16), (4, 16, 2));
    // The next multiple of six above 255 is 258, beyond the most there are: the one before.
    assert_eq!(counts(270.0, 255), (3, 252, 42));
    // Parts of a sphere, with two segments to a wedge: a ring more than segments around the
    // axis, each of 13 controls between the rims, and at each pole the pole, a node on each
    // spoke, of which there is one more than wedges, and a node inside each wedge.
    let paths = [half_circle(512)];
    for (angle, wedges) in [(90.0, 1), (180.0, 2), (270.0, 3), (-180.0, 2)] {
        let around = 2 * wedges * 2;
        let request = about_z(angle, 16, around - 1);
        let built = revolved(&polylines(&paths, true), None, &request).unwrap();
        assert_eq!(poles(&built), 2, "{angle}");
        let cage = &built;
        let (first, grid) = ((around + 1) * 13, 1 + (wedges + 1) + wedges);
        assert_eq!(cage.points.len(), first + 2 * grid);
        assert_eq!(cage.faces.len(), around * 12 + 2 * wedges * 4);
        // The two ends of the turn are open from pole to pole: twelve edges between the rims
        // and two along a spoke at each pole.
        assert_eq!(open_edges(cage), 2 * (12 + 2 * 2), "{angle}");
        // Both poles lie on the edge of the sheet and stay where they are.
        assert_eq!(cage.corners, [first, first + grid]);
        assert!(near(cage.points[first], m(0.0, 0.0)));
        assert!(near(cage.points[first + grid], m(0.0, 20.0)));
        // Every vertex has its point of the surface on the sphere, or on a chord of the half
        // circle within 0.00005 of it.
        for point in limit_points(cage) {
            let off = point.dist(m(0.0, 10.0)) - 10.0;
            assert!((-1e-4..1e-9).contains(&off), "{angle} {off}");
        }
    }
}

#[test]
fn a_profile_square_to_the_axis_from_a_pole_is_a_disc_of_one_grid() {
    // A line from the axis out to radius 10 in two segments: the grid of the pole reaches its
    // free end, so the only ring is the rim, and there are no quads but the grid's sixteen.
    let paths = [vec![m(0.0, 0.0), m(10.0, 0.0)]];
    let built = turn(&paths, &about_z(360.0, 2, 16)).unwrap();
    assert_eq!(poles(&built), 1);
    let cage = &built;
    assert_eq!(
        (cage.around, cage.points.len(), cage.faces.len()),
        (1, 16 + 9, 16)
    );
    assert_eq!(open_edges(cage), 16);
    assert!(cage.points.iter().all(|point| point.z.abs() < 1e-12));
    // The edge of the disc passes through the end of the line at every step, and the node on a
    // spoke lies half way out.
    let surface = limit_points(cage);
    for (ring, edge) in surface.iter().enumerate().take(16) {
        assert!(near(*edge, turned(m(10.0, 0.0), 22.5 * ring as f64)));
    }
    assert!(near(surface[17], m(5.0, 0.0)));
    // Drawn outward and turned right-handed it faces against the axis; drawn inward, along it.
    let faces = |cage: &ProfileCage| {
        let at: Vec<Vec3> = cage.faces[0]
            .iter()
            .map(|&index| cage.points[index])
            .collect();
        (at[2] - at[0]).cross(at[3] - at[1]).z
    };
    assert!(faces(cage) < 0.0);
    let inward = revolved(&polylines(&paths, false), None, &about_z(360.0, 2, 16)).unwrap();
    assert!(faces(&inward) > 0.0);
    assert_eq!(open_edges(&inward), 16);
}

#[test]
fn a_turn_is_refused_for_what_is_wrong_with_the_settings_the_axis_or_the_profile() {
    let refused = |paths: &[Vec<Vec3>], turn: &Turn| {
        revolved(&polylines(paths, true), None, turn).map(|built| poles(&built))
    };
    let line = [vec![m(10.0, 0.0), m(10.0, 20.0)]];
    let with = |change: &dyn Fn(&mut Turn)| {
        let mut turn = about_z(360.0, 4, 8);
        change(&mut turn);
        refused(&line, &turn)
    };
    assert_eq!(with(&|_| ()), Ok(0));
    let out_of_range: [&dyn Fn(&mut Turn); 11] = [
        &|t| t.angle = 0.0,
        &|t| t.angle = 0.0005,
        &|t| t.angle = -360.5,
        &|t| t.angle = f64::NAN,
        &|t| t.segments = 0,
        &|t| t.segments = MAX_SEGMENTS + 1,
        &|t| t.around = 0,
        &|t| t.around = MAX_AROUND + 1,
        // Once round takes three steps at the least; short of half way round takes one.
        &|t| t.around = 2,
        &|t| t.corner_angle = 0.5,
        &|t| t.corner_angle = 181.0,
    ];
    for change in out_of_range {
        assert_eq!(with(change), Err(Refused::Settings));
    }
    assert_eq!(with(&|t| (t.angle, t.around) = (179.0, 1)), Ok(0));
    assert_eq!(with(&|t| t.angle = -0.001), Ok(0));
    // A closed profile takes three segments at the least.
    assert_eq!(
        refused(&rectangle(), &about_z(360.0, 2, 8)),
        Err(Refused::Settings)
    );
    let no_axis: [&dyn Fn(&mut Turn); 4] = [
        &|t| t.direction = Vec3::ZERO,
        &|t| t.direction = Vec3::new(f64::NAN, 0.0, 1.0),
        &|t| t.origin = Vec3::new(0.0, f64::INFINITY, 0.0),
        &|t| t.origin = Vec3::new(0.0, 0.0, 100_001.0),
    ];
    for change in no_axis {
        assert_eq!(with(change), Err(Refused::Axis));
    }
    // An axis of any length through any point of it is the same axis.
    assert_eq!(
        with(&|t| (t.origin, t.direction) = (m(0.0, -7.0), Vec3::Z * -3.0)),
        Ok(0)
    );
    let turn = about_z(360.0, 4, 8);
    assert_eq!(refused(&[], &turn), Err(Refused::Source));
    assert_eq!(refused(&[vec![m(10.0, 0.0)]], &turn), Err(Refused::Source));
    let far = [vec![m(10.0, 0.0), m(1e6, 0.0)]];
    assert_eq!(refused(&far, &turn), Err(Refused::Source));
    // Two lines of which the second starts 1 mm from the end of the first.
    let apart = [
        vec![m(10.0, 0.0), m(10.0, 20.0)],
        vec![m(10.0, 21.0), m(15.0, 30.0)],
    ];
    assert_eq!(refused(&apart, &turn), Err(Refused::Gap));
    // Out along a line and back: a closed profile round no area.
    let flat = [
        vec![m(10.0, 0.0), m(10.0, 20.0)],
        vec![m(10.0, 20.0), m(10.0, 0.0)],
    ];
    assert_eq!(refused(&flat, &turn), Err(Refused::NotFlat));
    // On the axis, across it, and out of its plane.
    assert_eq!(
        refused(&[vec![m(0.0, 0.0), m(0.0, 20.0)]], &turn),
        Err(Refused::OnAxis)
    );
    let across = [vec![m(-5.0, 0.0), m(10.0, 20.0)]];
    assert_eq!(refused(&across, &turn), Err(Refused::OffPlane));
    let lifted = [vec![m(10.0, 0.0), Vec3::new(5.0, 1.0, 10.0), m(10.0, 20.0)]];
    assert_eq!(refused(&lifted, &turn), Err(Refused::OffPlane));
    // An end within a thousandth of the widest radius of the axis, but not on it, would leave
    // a pinhole: 0.005 of 10. Within a millionth, 0.000001 of 10, it is on the axis.
    let hair = [vec![m(0.005, 5.0), m(10.0, 0.0)]];
    assert_eq!(refused(&hair, &turn), Err(Refused::NearAxis));
    let on = [vec![m(1e-6, 5.0), m(10.0, 0.0)]];
    assert_eq!(refused(&on, &turn), Ok(1));
    assert_eq!(refused(&[vec![m(0.02, 5.0), m(10.0, 0.0)]], &turn), Ok(0));
    let ring = sides(&[m(0.005, 0.0), m(10.0, 0.0), m(10.0, 5.0), m(0.005, 5.0)]);
    assert_eq!(refused(&ring, &turn), Err(Refused::NearAxis));
    // The axis may be met at the ends only, or along one whole side of a closed profile.
    let dips = [vec![m(10.0, 0.0), m(0.0, 5.0), m(10.0, 10.0)]];
    assert_eq!(refused(&dips, &turn), Err(Refused::Touches));
    let point = sides(&[m(0.0, 0.0), m(10.0, 0.0), m(10.0, 5.0)]);
    assert_eq!(refused(&point, &turn), Err(Refused::Touches));
    let twice = sides(&[
        m(0.0, 0.0),
        m(0.0, 2.0),
        m(5.0, 3.0),
        m(0.0, 4.0),
        m(0.0, 6.0),
        m(9.0, 3.0),
    ]);
    assert_eq!(refused(&twice, &turn), Err(Refused::Touches));
    // Two poles take a segment between their rims and one to each grid.
    let arc = [half_circle(64)];
    assert_eq!(refused(&arc, &about_z(360.0, 2, 8)), Err(Refused::TwoPoles));
    assert_eq!(refused(&arc, &about_z(360.0, 3, 8)), Ok(2));
    // A closed profile that crosses itself beside the axis: a bow tie.
    let bow = sides(&[m(10.0, 0.0), m(20.0, 0.0), m(10.0, 10.0), m(20.0, 10.0)]);
    assert_eq!(refused(&bow, &turn), Err(Refused::MeetsItself));
    // One corner divides an open profile into two parts, each of which takes a segment.
    let bent = [vec![m(10.0, 0.0), m(20.0, 0.0), m(20.0, 10.0)]];
    assert_eq!(
        refused(&bent, &about_z(360.0, 1, 8)),
        Err(Refused::Corners(2))
    );
    assert_eq!(refused(&bent, &about_z(360.0, 2, 8)), Ok(0));
    // Closed ends as an extrusion's: an L has a sharp corner that turns inward.
    let l_shape = sides(&[
        m(10.0, 0.0),
        m(50.0, 0.0),
        m(50.0, 10.0),
        m(20.0, 10.0),
        m(20.0, 30.0),
        m(10.0, 30.0),
    ]);
    assert_eq!(
        refused(&l_shape, &about_z(90.0, 16, 8)),
        Err(Refused::InwardCorner)
    );
    assert_eq!(refused(&l_shape, &about_z(360.0, 16, 8)), Ok(0));
    // Stations closer together than two points may be.
    let short = [vec![m(10.0, 0.0), m(10.0, 1e-6)]];
    assert_eq!(
        refused(&short, &about_z(360.0, 16, 8)),
        Err(Refused::Crowded)
    );
}

#[test]
fn the_point_on_the_surface_is_weighed_as_the_form_weighs_it() {
    // A square of 3 by 3 quads: vertices 0 to 15 row by row, 5 the first one inside.
    let quad = |row: usize, column: usize| {
        let first = row * 4 + column;
        vec![first, first + 1, first + 5, first + 4]
    };
    let faces: Vec<Vec<usize>> = (0..3)
        .flat_map(|row| (0..3).map(move |column| quad(row, column)))
        .collect();
    // With one control at (1, 0, 0) and the others at the origin, the x of a vertex's point on
    // the surface is the weight of that control.
    let weight = |creases: &[[usize; 2]], corners: &[usize], vertex: usize, control: usize| {
        let stencils = limit::stencils(16, &faces, creases, corners).unwrap();
        let mut points = vec![Vec3::ZERO; 16];
        points[control] = Vec3::X;
        limit::limits(&points, &stencils)[vertex].x
    };
    let is = |weight: f64, expected: f64| (weight - expected).abs() < 1e-15;
    // Inside, where four quads meet: 16 of the vertex, 4 of each neighbour along an edge and 1
    // of each across a quad, over 4 x 9 = 36.
    assert!(is(weight(&[], &[], 5, 5), 16.0 / 36.0));
    for neighbour in [1, 4, 6, 9] {
        assert!(is(weight(&[], &[], 5, neighbour), 4.0 / 36.0));
    }
    for across in [0, 2, 8, 10] {
        assert!(is(weight(&[], &[], 5, across), 1.0 / 36.0));
    }
    assert!(is(weight(&[], &[], 5, 3), 0.0));
    // On the open edge: four sixths of the vertex and a sixth of each neighbour along the
    // edge, and nothing of the one inside.
    assert!(is(weight(&[], &[], 1, 1), 4.0 / 6.0));
    assert!(is(weight(&[], &[], 1, 0), 1.0 / 6.0) && is(weight(&[], &[], 1, 2), 1.0 / 6.0));
    assert!(is(weight(&[], &[], 1, 5), 0.0));
    // A corner of the sheet is rounded off between its two edges unless it is fixed.
    assert!(is(weight(&[], &[], 0, 0), 4.0 / 6.0) && is(weight(&[], &[], 0, 4), 1.0 / 6.0));
    assert!(is(weight(&[], &[0], 0, 0), 1.0) && is(weight(&[], &[0], 0, 4), 0.0));
    // Along two sharp edges inside, as along the open edge; where one ends, as without it;
    // where one meets the open edge, three sharp edges meet and the vertex is its own point.
    let crease = [[4, 5], [5, 6]];
    assert!(is(weight(&crease, &[], 5, 5), 4.0 / 6.0));
    assert!(is(weight(&crease, &[], 5, 4), 1.0 / 6.0) && is(weight(&crease, &[], 5, 1), 0.0));
    assert!(is(weight(&crease, &[], 6, 6), 16.0 / 36.0));
    assert!(is(weight(&crease, &[], 4, 4), 1.0) && is(weight(&crease, &[], 4, 0), 0.0));
    // Where three quads meet, as at a corner of a cube: 9 of the vertex, 4 of each neighbour
    // and 1 of each across a quad, over 3 x 8 = 24.
    let cube = [
        vec![0, 1, 2, 3],
        vec![4, 7, 6, 5],
        vec![0, 4, 5, 1],
        vec![1, 5, 6, 2],
        vec![2, 6, 7, 3],
        vec![3, 7, 4, 0],
    ];
    let stencils = limit::stencils(8, &cube, &[], &[]).unwrap();
    let at = |control: usize| {
        let mut points = vec![Vec3::ZERO; 8];
        points[control] = Vec3::X;
        limit::limits(&points, &stencils)[0].x
    };
    assert!(is(at(0), 9.0 / 24.0));
    assert!(
        [1, 3, 4]
            .into_iter()
            .all(|neighbour| is(at(neighbour), 4.0 / 24.0))
    );
    assert!(
        [2, 5, 7]
            .into_iter()
            .all(|across| is(at(across), 1.0 / 24.0))
    );
    assert!(is(at(6), 0.0));
    // The controls of the cube whose surface passes through its own corners: by symmetry each
    // is its corner times one factor f. The three neighbours of the corner (1, 1, 1) add up to
    // (1, 1, 1) and the three across its quads to (-1, -1, -1), so its point on the surface is
    // f (9 + 4 - 1) / 24 = f / 2 of the corner, and f = 2.
    let corner = |index: usize| {
        let sign = |bit: usize| if index & bit == 0 { -1.0 } else { 1.0 };
        Vec3::new(sign(1), sign(2), sign(4))
    };
    // The cube's corners in the order of its faces above: 0 to 3 round the bottom, 4 to 7 above
    // them.
    let order = [0, 1, 3, 2, 4, 5, 7, 6];
    let targets: Vec<Vec3> = order.into_iter().map(corner).collect();
    let mut points = targets.clone();
    let rounds = limit::interpolate(&mut points, &cube, &[], &[], &targets, 2.0).unwrap();
    for (point, target) in points.iter().zip(&targets) {
        assert!(point.dist(*target * 2.0) < 1e-11, "{point:?}");
    }
    // Each round halves what is lacking: from sqrt 3 / 2 to 3e-12 in some forty rounds.
    assert!((30..50).contains(&rounds), "{rounds}");
    // A face that is no quad, a vertex beyond the controls and a missing target are refused.
    let triangle = [vec![0, 1, 2]];
    assert_eq!(
        limit::interpolate(&mut points, &triangle, &[], &[], &targets, 2.0),
        Err(Refused::Settle)
    );
    let beyond = [vec![0, 1, 2, 8]];
    assert_eq!(
        limit::interpolate(&mut points, &beyond, &[], &[], &targets, 2.0),
        Err(Refused::Settle)
    );
    assert_eq!(
        limit::interpolate(&mut points, &cube, &[], &[], &targets[..7], 2.0),
        Err(Refused::Settle)
    );
    // Controls that are no numbers do not settle.
    let mut wrong = targets.clone();
    wrong[3].x = f64::NAN;
    assert_eq!(
        limit::interpolate(&mut wrong, &cube, &[], &[], &targets, 2.0),
        Err(Refused::Settle)
    );
}

#[test]
fn a_curve_on_the_axis_is_no_profile_and_points_reach_from_the_axis_by_their_radius() {
    // A curve is on the axis when every point of it is: within 0.0000001, or a millionth of
    // how far the profile reaches from the axis, 0.00002 for a profile 20 from it.
    let line = [m(0.0, 2.0), m(0.0, 5.0), m(0.0, 30.0)];
    assert!(on_axis(&line, Vec3::ZERO, Vec3::Z * 2.0, 20.0));
    let leaning = |off: f64| [m(off, 2.0), m(0.0, 30.0)];
    assert!(on_axis(&leaning(1.5e-5), Vec3::ZERO, Vec3::Z, 20.0));
    assert!(!on_axis(&leaning(2.5e-5), Vec3::ZERO, Vec3::Z, 20.0));
    assert!(on_axis(&[m(5e-8, 2.0)], Vec3::ZERO, Vec3::Z, 0.0));
    assert!(!on_axis(&[m(2e-7, 2.0)], Vec3::ZERO, Vec3::Z, 0.0));
    // The curve's own length does not count: a line 10000 long at 0.005 from the axis lies on
    // it only for a profile that reaches 5000 or more from it.
    let long = [m(0.005, 0.0), m(0.005, 10000.0)];
    assert!(!on_axis(&long, Vec3::ZERO, Vec3::Z, 0.005));
    assert!(!on_axis(&long, Vec3::ZERO, Vec3::Z, 4900.0));
    assert!(on_axis(&long, Vec3::ZERO, Vec3::Z, 5100.0));
    assert!(!on_axis(&line, Vec3::ZERO, Vec3::X, 20.0));
    assert!(!on_axis(&line, Vec3::X, Vec3::Z, 20.0));
    assert!(!on_axis(&line, Vec3::ZERO, Vec3::ZERO, 20.0));
    assert!(!on_axis(&[], Vec3::ZERO, Vec3::Z, 20.0));
    // How far points reach from an axis: (3, 4, 7) lies 5 from the Z axis and (1, 0, -2) lies
    // 1 from it; from the line along Z through (3, 4, 0) the second lies sqrt(4 + 16) = 4.472136.
    let points = [Vec3::new(3.0, 4.0, 7.0), Vec3::new(1.0, 0.0, -2.0)];
    assert!((reach_from_axis(&points, Vec3::ZERO, Vec3::Z * 2.0) - 5.0).abs() < 1e-12);
    let beside = reach_from_axis(&points, Vec3::new(3.0, 4.0, 0.0), -Vec3::Z);
    assert!((beside - 4.472_136).abs() < 1e-6);
    assert!(reach_from_axis(&[], Vec3::ZERO, Vec3::Z).abs() < 1e-300);
    assert!(reach_from_axis(&points, Vec3::ZERO, Vec3::ZERO).abs() < 1e-300);
}

#[test]
fn an_open_profile_that_crosses_or_touches_itself_is_refused() {
    let refused = |points: &[Vec3], tolerance: f64| {
        let path = Path {
            points,
            pieces: &[],
            tolerance,
            forward: true,
        };
        revolved(&[path], None, &about_z(360.0, 8, 8)).map(|built| poles(&built))
    };
    // Out, back and out again across the way out: the first and the third side cross at
    // (15, 5).
    let crossed = [m(10.0, 0.0), m(20.0, 10.0), m(10.0, 10.0), m(20.0, 0.0)];
    assert_eq!(refused(&crossed, 0.0), Err(Refused::MeetsItself));
    // A hook whose end lies on its own first side, at (15, 0); it is no profile either as two
    // curves, the second drawn against the chain.
    let touching = [m(10.0, 0.0), m(20.0, 0.0), m(20.0, 10.0), m(15.0, 0.0)];
    assert_eq!(refused(&touching, 0.0), Err(Refused::MeetsItself));
    let halves = [
        touching[..2].to_vec(),
        vec![touching[3], touching[2], touching[1]],
    ];
    let mut paths = polylines(&halves, true);
    paths[1].forward = false;
    assert_eq!(
        revolved(&paths, None, &about_z(360.0, 8, 8)).map(|built| poles(&built)),
        Err(Refused::MeetsItself)
    );
    // The hook ending 1 short of that side meets nothing.
    let hook = [m(10.0, 0.0), m(20.0, 0.0), m(20.0, 10.0), m(15.0, 1.0)];
    assert_eq!(refused(&hook, 0.0), Ok(0));
    // An open profile has no side from its last point back to its first: on this N that side
    // would cross the diagonal at (15, 5).
    let letter = [m(10.0, 0.0), m(10.0, 10.0), m(20.0, 0.0), m(20.0, 10.0)];
    assert_eq!(refused(&letter, 0.0), Ok(0));
    // Chords that lie up to 0.5 from their curves touch within 1 of one another, unless the
    // chain between them is a thin tip. This one runs up from (10, 0), 20 across and back down
    // to end 0.6 above the side it started with; from its last side back to its first there is
    // no chain, and so no tip.
    let curl = [
        m(10.0, 0.0),
        m(12.0, 0.0),
        m(12.0, 20.0),
        m(8.0, 20.0),
        m(8.0, 0.6),
        m(10.5, 0.6),
    ];
    assert_eq!(refused(&curl, 0.5), Err(Refused::MeetsItself));
    assert_eq!(refused(&curl, 0.0), Ok(0));
    // A thin tip of an open profile is none that touches: 20 out, round a tip 0.6 wide and
    // back beside the way out.
    let tip = [
        m(10.0, 0.0),
        m(30.0, 0.0),
        m(30.2, 0.3),
        m(30.0, 0.6),
        m(10.0, 0.6),
    ];
    assert_eq!(refused(&tip, 0.5), Ok(0));
}

#[test]
fn an_open_profile_that_runs_back_along_its_own_side_is_refused() {
    let refused = |points: &[Vec3]| {
        let path = Path {
            points,
            pieces: &[],
            tolerance: 0.0,
            forward: true,
        };
        revolved(&[path], None, &about_z(360.0, 2, 8)).map(|built| poles(&built))
    };
    // Out to (20, 10) and halfway back along the same side: the two sides share the stretch
    // from (15, 5) to (20, 10), not only their corner.
    let retraced = [m(10.0, 0.0), m(20.0, 10.0), m(15.0, 5.0)];
    assert_eq!(refused(&retraced), Err(Refused::MeetsItself));
    // Back past where it set out, to (5, -5): the start (10, 0) lies on the second side.
    let overshot = [m(10.0, 0.0), m(20.0, 10.0), m(5.0, -5.0)];
    assert_eq!(refused(&overshot), Err(Refused::MeetsItself));
    // The same run back from the other end: the first side lies on the second.
    let reversed = [m(15.0, 5.0), m(20.0, 10.0), m(10.0, 0.0)];
    assert_eq!(refused(&reversed), Err(Refused::MeetsItself));
    // A turn of 179 degrees is a tight corner and no more. The first side heads at 45 degrees,
    // so the second, 10 long, heads at 224 degrees, along (-cos 44°, -sin 44°) =
    // (-0.719340, -0.694658), and ends at (12.806602, 3.053416); that end lies
    // 10 sin 1° = 0.174524 from the first side.
    let tight = [m(10.0, 0.0), m(20.0, 10.0), m(12.806_602, 3.053_416)];
    assert_eq!(refused(&tight), Ok(0));
}

/// The curve of the smooth `pieces` through `points`, its chords up to 0.35 from it.
fn smooth<'a>(points: &'a [Vec3], pieces: &'a [Piece], forward: bool) -> Path<'a> {
    Path {
        points,
        pieces,
        tolerance: 0.35,
        forward,
    }
}

#[test]
fn a_pole_is_pointed_by_the_direction_of_its_curve_and_not_of_its_first_chord() {
    // The half circle as six chords of 30 degrees. Its first chord leaves the axis at 75
    // degrees, which with its mirror image is a corner of 30 degrees; the circle itself leaves
    // square to the axis, and that is no corner at all.
    let arc = half_circle(6);
    let whole = [Piece {
        last: 6,
        tangents: [Vec3::X, -Vec3::X],
    }];
    let mut request = about_z(360.0, 6, 8);
    request.corner_angle = 20.0;
    // Eight rings of the stations 1 to 5, and a pole with one quad to each quarter at each end.
    let ball = revolved(&[smooth(&arc, &whole, true)], None, &request).unwrap();
    assert_eq!(poles(&ball), 2);
    assert!(ball.corners.is_empty());
    assert_eq!(
        (ball.points.len(), ball.faces.len()),
        (8 * 5 + 2, 8 * 4 + 2 * 4)
    );
    // The same chords as a polyline are a profile with those corners: both poles stay.
    let chords = turn(std::slice::from_ref(&arc), &request).unwrap();
    assert_eq!(chords.corners.len(), 2);
    // The half disc, which loses its side on the axis, leaves the axis as its arc does, whether
    // the arc or the side is drawn first.
    let side = [vec![m(0.0, 20.0), m(0.0, 0.0)]];
    let line = polylines(&side, true);
    for paths in [
        [smooth(&arc, &whole, true), line[0]],
        [line[0], smooth(&arc, &whole, true)],
    ] {
        let disc = revolved(&paths, None, &request).unwrap();
        assert_eq!(poles(&disc), 2);
        assert!(disc.corners.is_empty());
    }
    // A quarter of the circle up to (10, 10) and a line from there to the axis at (0, 25): the
    // line arrives at 33.7 degrees to the axis, a corner of 112.6 degrees that stays, and the
    // arc leaves square to it. Only the pole at (0, 25) is fixed, whichever way it is drawn.
    let quarter = [
        on_half_circle(0.0),
        on_half_circle(30.0),
        on_half_circle(60.0),
        on_half_circle(90.0),
    ];
    let piece = [Piece {
        last: 3,
        tangents: [Vec3::X, Vec3::Z],
    }];
    let roof = [m(10.0, 10.0), m(0.0, 25.0)];
    let straight = |forward| Path {
        points: &roof,
        pieces: &[],
        tolerance: 0.0,
        forward,
    };
    for paths in [
        [smooth(&quarter, &piece, true), straight(true)],
        [straight(false), smooth(&quarter, &piece, false)],
    ] {
        let drop = revolved(&paths, None, &request).unwrap();
        assert_eq!(poles(&drop), 2);
        let fixed: Vec<Vec3> = drop.corners.iter().map(|&c| drop.points[c]).collect();
        assert_eq!(fixed.len(), 1);
        assert!(near(fixed[0], m(0.0, 25.0)), "{fixed:?}");
    }
}

#[test]
fn a_positive_angle_turns_toward_the_side_given_whichever_way_the_axis_points() {
    // A line of 20 at radius 10 on +X, a quarter turn in four steps: the last of five rings of
    // three starts on the corner (10, 0, 0) turned by 90 degrees.
    let paths = [vec![m(10.0, 0.0), m(10.0, 20.0)]];
    let last_ring = |direction: Vec3, toward: Option<Vec3>, angle: f64| {
        let mut request = about_z(angle, 2, 4);
        request.direction = direction;
        let cage = revolved(&polylines(&paths, true), toward, &request).unwrap();
        // Faces point away from the axis however it is turned.
        for face in &cage.faces {
            let at: Vec<Vec3> = face.iter().map(|&index| cage.points[index]).collect();
            let centre = (at[0] + at[1] + at[2] + at[3]) * 0.25;
            let away = Vec3::new(centre.x, centre.y, 0.0);
            assert!((at[2] - at[0]).cross(at[3] - at[1]).dot(away) > 0.0);
        }
        // An end of the line, whichever: where it lies seen along the axis.
        Vec3::new(cage.points[12].x, cage.points[12].y, 0.0)
    };
    let (left, right) = (Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -10.0, 0.0));
    // Without a side it turns right-handed about the axis as given: from +X to +Y about +Z,
    // and to -Y about -Z.
    assert!(near(last_ring(Vec3::Z, None, 90.0), left));
    assert!(near(last_ring(-Vec3::Z, None, 90.0), right));
    // Toward +Y it ends on +Y about either, and toward -Y on -Y; a negative angle turns away
    // from that side.
    for direction in [Vec3::Z, -Vec3::Z] {
        assert!(near(last_ring(direction, Some(Vec3::Y), 90.0), left));
        assert!(near(
            last_ring(direction, Some(-Vec3::Y * 3.0), 90.0),
            right
        ));
        assert!(near(last_ring(direction, Some(Vec3::Y), -90.0), right));
    }
    // A closed profile turned toward either side is the same solid, faces outward: a quarter
    // of the ring of the first test with closed ends.
    let ring = |toward: Option<Vec3>| {
        let request = about_z(90.0, 12, 4);
        volume(&revolved(&polylines(&rectangle(), true), toward, &request).unwrap())
    };
    let plain = ring(None);
    assert!(plain > 4000.0, "{plain}");
    assert!((ring(Some(Vec3::Y)) - plain).abs() < 1e-8);
    assert!((ring(Some(-Vec3::Y)) - plain).abs() < 1e-8);
}

#[test]
fn rings_closer_together_than_two_points_may_be_are_refused() {
    // A line at radius 1 turned by 0.001 degrees, 0.0000174533 of arc: in 128 steps the rings
    // lie 0.000000136 apart, and in 256 steps 0.000000068, less than the 0.0000001 between two
    // points.
    let paths = [vec![m(1.0, 0.0), m(1.0, 20.0)]];
    let steps = |around: usize| turn(&paths, &about_z(0.001, 4, around)).map(|built| poles(&built));
    assert_eq!(steps(128), Ok(0));
    assert_eq!(steps(256), Err(Refused::Crowded));
    // It is the station nearest the axis that counts: this line slants in from radius 3 to 1.
    let slanted = [vec![m(3.0, 0.0), m(1.0, 20.0)]];
    let refused = turn(&slanted, &about_z(0.001, 4, 256)).map(|built| poles(&built));
    assert_eq!(refused, Err(Refused::Crowded));
    // Twice as far out, 256 rings are as far apart as 128 at radius 1.
    let wide = [vec![m(2.0, 0.0), m(2.0, 20.0)]];
    let kept = turn(&wide, &about_z(0.001, 4, 256)).map(|built| poles(&built));
    assert_eq!(kept, Ok(0));
}

#[test]
fn a_step_of_a_half_turn_or_more_around_the_axis_is_refused() {
    // The rectangle in four segments, one to a side, with closed ends. With one step around
    // the axis it is a prism between its two end planes, of six quads. Seen along the axis the
    // prism stands on the figure with the corners (10, 0), (20, 0) and those two turned by
    // the angle, whose area is (400 - 100) / 2 times the sine of the angle, and it is 20 high:
    // 3000 for a quarter turn, and 3000 sin 179 = 52.357 just short of a half turn.
    let paths = rectangle();
    let built = |angle: f64, around: usize, symmetric: bool| {
        let mut request = about_z(angle, 4, around);
        request.symmetric = symmetric;
        let cage = turn(&paths, &request)?;
        assert_eq!(open_edges(&cage), 0);
        Ok((cage.faces.len(), volume(&cage)))
    };
    let (faces, quarter) = built(90.0, 1, false).unwrap();
    assert_eq!(faces, 6);
    assert!((quarter - 3000.0).abs() < 1e-8, "{quarter}");
    let (_, flat) = built(179.0, 1, false).unwrap();
    assert!((flat - 52.357).abs() < 1e-3, "{flat}");
    // Half way round, the two rings lie across the axis from each other and the prism has no
    // volume. Further round, the straight way from one ring to the next is the short way,
    // against the turn: three quarters round, the prism would be the quarter's with its faces
    // inward, of volume -3000. Whichever way it turns and wherever it starts, and as near a
    // half turn as an angle is told from one.
    for angle in [180.0, 270.0, -270.0, 359.0, 180.0 - 1e-12] {
        for symmetric in [false, true] {
            let refused = built(angle, 1, symmetric);
            assert_eq!(refused, Err(Refused::WideStep), "{angle} {symmetric}");
        }
    }
    // Two steps of 135 degrees take it three quarters round, in ten quads. Seen along the
    // axis, a row of controls is p0, c and p2 times its radius: p at 0, 135 and 270 degrees on
    // the unit circle, and c the control between two held ends whose curve passes through p1,
    // (6 p1 - p0 - p2) / 4. The area between the rows of radius 10 and 20 is 150 times
    // p0 x c + c x p2 = (12 sin 135 - 2 sin 270) / 4 = 2.621320: a volume of 7863.961.
    for symmetric in [false, true] {
        let (faces, three_quarters) = built(270.0, 2, symmetric).unwrap();
        assert_eq!(faces, 10);
        assert!((three_quarters - 7863.961).abs() < 1e-3, "{three_quarters}");
    }
    // Two steps of 179.5 degrees still turn the right way: (12 sin 179.5 - 2 sin 359) / 4 =
    // 0.034906, a volume of 104.717.
    let (_, sliver) = built(359.0, 2, false).unwrap();
    assert!((sliver - 104.717).abs() < 1e-3, "{sliver}");
    // A sheet is refused as a solid is: the line at radius 10 without closed ends.
    let line = [vec![m(10.0, 0.0), m(10.0, 20.0)]];
    let sheet = |angle: f64, around: usize| {
        turn(&line, &about_z(angle, 2, around)).map(|cage| cage.faces.len())
    };
    assert_eq!(sheet(270.0, 1), Err(Refused::WideStep));
    assert_eq!(sheet(270.0, 2), Ok(4));
    // A profile on the axis takes two segments for each started quarter by itself, so one
    // asked for three quarters of a turn makes six: seven rings of the seven stations between
    // the rims of the half circle in eight segments, and at each pole the pole and a quad to
    // each of three wedges.
    let ball = turn(&[half_circle(64)], &about_z(270.0, 8, 1)).unwrap();
    assert_eq!(poles(&ball), 2);
    assert_eq!(
        (ball.points.len(), ball.faces.len()),
        (7 * 7 + 2, 6 * 6 + 2 * 3)
    );
}

#[test]
fn the_controls_settle_as_closely_wherever_on_the_axis_its_point_lies() {
    // The ball of the half circle about the same axis, given by a point of it 90000 below the
    // ball: its surface passes through the stations within the same 0.000000001. Measured
    // by how far the ball lies from that point, it would be left 0.00000009 off them.
    let paths = [half_circle(512)];
    let mut request = about_z(360.0, 16, 16);
    request.origin = m(0.0, -90_000.0);
    let cage = turn(&paths, &request).unwrap();
    let surface = limit_points(&cage);
    for ring in 0..16 {
        for column in 0..13 {
            let station = on_half_circle(11.25 * (column + 2) as f64);
            let expected = turned(station, 22.5 * ring as f64);
            assert!(
                near(surface[ring * 13 + column], expected),
                "{ring} {column}"
            );
        }
    }
}

#[test]
fn a_turn_takes_no_more_quads_than_it_may_have() {
    // The ring of the first test has 16 x 12 quads.
    let capped = |paths: &[Vec<Vec3>], request: &Turn, faces: usize| {
        let request = Turn { faces, ..*request };
        turn(paths, &request).map(|built| poles(&built))
    };
    let ring = about_z(360.0, 12, 16);
    assert_eq!(capped(&rectangle(), &ring, 192), Ok(0));
    assert_eq!(capped(&rectangle(), &ring, 191), Err(Refused::Faces(192)));
    // With closed ends a quarter of it has 4 x 12 and 8 at each end, and the half circle has
    // 16 x 12 and the 16 of the grid at each pole.
    let quarter = about_z(90.0, 12, 4);
    assert_eq!(capped(&rectangle(), &quarter, 64), Ok(0));
    assert_eq!(capped(&rectangle(), &quarter, 63), Err(Refused::Faces(64)));
    let ball = about_z(360.0, 16, 16);
    assert_eq!(capped(&[half_circle(512)], &ball, 224), Ok(2));
    assert_eq!(
        capped(&[half_circle(512)], &ball, 223),
        Err(Refused::Faces(224))
    );
}

#[test]
fn the_cells_beside_a_pointed_tip_are_as_long_as_the_caller_chooses() {
    // The cone of the test of a pointed tip: its slant leaves the tip with a station 2.032789
    // away and a grid two cells deep, and with the cells of `TIPS` (at most 0.005 / 0.085 =
    // 0.0588, the spacing doubling) takes 6 stations more: rings of 19 controls.
    let triangle = sides(&[m(0.0, 20.0), m(10.0, 0.0), m(0.0, 0.0)]);
    let controls = |tips: TipCells| {
        let request = Turn {
            tips,
            ..about_z(360.0, 16, 16)
        };
        turn(&triangle, &request).map(|cage| cage.around)
    };
    assert_eq!(controls(TIPS), Ok(19));
    // A lean of 0.01 lets a cell be 0.1176 long: 2.032789 / 32 = 0.0635 is short enough, which
    // 2 + 2 + 4 + 8 + 16 cells make, a station at one cell and four rings: 5 stations, rings of
    // 18.
    assert_eq!(controls(TipCells { lean: 0.01, ..TIPS }), Ok(18));
    // Rings whose spacing grows four times: 2.032789 / 0.0588 = 34.6 cells, which 2 + 4 + 16 +
    // 64 = 86 are the first to reach, a station at one cell and three rings: 4, rings of 17.
    assert_eq!(
        controls(TipCells {
            growth: 4.0,
            ..TIPS
        }),
        Ok(17)
    );
    // A grid of two cells deeper than one takes cells of 0.0025: 2.032789 / 0.0025 = 813.1
    // cells, which 2 + 2 + 4 + ... + 512 = 1024 are the first to reach, a station at one cell
    // and nine rings: 10, rings of 23.
    let fine = TipCells {
        coarse_depth: 1,
        ..TIPS
    };
    assert_eq!(controls(fine), Ok(23));
    // A lean or a cell of no length, and a spacing that does not grow, are refused.
    for tips in [
        TipCells { lean: 0.0, ..TIPS },
        TipCells {
            fine_cell: f64::NAN,
            ..TIPS
        },
        TipCells {
            growth: 1.0,
            ..TIPS
        },
    ] {
        assert_eq!(controls(tips), Err(Refused::Settings));
    }
}

/// The outline of a rectangle 10 wide from radius `inner` and 20 high from height 0, its
/// corners rounded to radius 1, each quarter circle as eight chords of 11.25 degrees: a path
/// to each side and each corner, anticlockwise from the bottom side, or from the outer side.
fn rounded_rectangle(inner: f64, outer_first: bool) -> Vec<Vec<Vec3>> {
    let (near, far) = (inner, inner + 10.0);
    let quarter = |r: f64, z: f64, from: f64| -> Vec<Vec3> {
        let point = |step: u32| {
            let degrees = from + 11.25 * f64::from(step);
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            m(r + cos, z + sin)
        };
        (0..=8).map(point).collect()
    };
    let mut paths = vec![
        vec![m(near + 1.0, 0.0), m(far - 1.0, 0.0)],
        quarter(far - 1.0, 1.0, -90.0),
        vec![m(far, 1.0), m(far, 19.0)],
        quarter(far - 1.0, 19.0, 0.0),
        vec![m(far - 1.0, 20.0), m(near + 1.0, 20.0)],
        quarter(near + 1.0, 19.0, 90.0),
        vec![m(near, 19.0), m(near, 1.0)],
        quarter(near + 1.0, 1.0, 180.0),
    ];
    if outer_first {
        paths.rotate_left(2);
    }
    paths
}

/// How near the curve through the stations of the closed profile `paths` in `segments`
/// segments comes to the Z axis, sampled at every thousandth of each span. The curve is the
/// uniform cubic B-spline over the controls, with the weights (1 - t)^3, 3t^3 - 6t^2 + 4,
/// -3t^3 + 3t^2 + 3t + 1 and t^3, each over 6, of four of them in a row.
fn sampled_least_radius(paths: &[Vec<Vec3>], segments: usize) -> f64 {
    let chain = joined(&polylines(paths, true)).unwrap();
    let section = Section::new(&chain.points, &chain.turns, true, 0.5, segments).unwrap();
    assert!(!section.sharp.contains(&true));
    let radii: Vec<f64> = section.controls.iter().map(|control| control.x).collect();
    let count = radii.len();
    let mut least = f64::INFINITY;
    for first in 0..count {
        let p: Vec<f64> = (0..4).map(|k| radii[(first + k) % count]).collect();
        for step in 0..1000 {
            let t = f64::from(step) / 1000.0;
            let (u, cube) = (1.0 - t, t * t * t);
            let weights = [
                u * u * u,
                3.0 * cube - 6.0 * t * t + 4.0,
                -3.0 * cube + 3.0 * t * t + 3.0 * t + 1.0,
                cube,
            ];
            let radius: f64 = weights.iter().zip(&p).map(|(w, p)| w * p).sum::<f64>() / 6.0;
            least = least.min(radius);
        }
    }
    least
}

#[test]
fn a_profile_whose_curve_swings_onto_the_axis_between_its_stations_is_refused() {
    // The rounded rectangle in sixteen segments, as Forms take by default: its lines meet its
    // arcs along them, so it has no sharp corner, and its stations lie 3.6 apart along 58.3 of
    // outline. Drawn from the bottom side with the inner side 0.05 from the axis, the curve
    // through them swings across the axis beside that side; drawn from the outer side it does
    // even with the inner side 0.2 from the axis. The turn of either would pass through the
    // axis: both are refused.
    let ring = about_z(360.0, 16, 16);
    for (inner, outer_first) in [(0.05, false), (0.2, true)] {
        let paths = rounded_rectangle(inner, outer_first);
        let least = sampled_least_radius(&paths, 16);
        assert!(least < 0.0, "{inner} {outer_first}: {least}");
        let refused = turn(&paths, &ring).map(|built| poles(&built));
        assert_eq!(
            refused,
            Err(Refused::CurveMeetsAxis),
            "{inner} {outer_first}"
        );
    }
    // From 2 to 12 the curve stays well clear of the axis whichever way it is drawn, and so does
    // the curve of the inner side at 0.2 drawn from the bottom side: they turn into rings.
    for (inner, outer_first) in [(2.0, false), (2.0, true), (0.2, false)] {
        let paths = rounded_rectangle(inner, outer_first);
        assert!(sampled_least_radius(&paths, 16) > 0.05);
        assert_eq!(turn(&paths, &ring).map(|built| poles(&built)), Ok(0));
    }
    // More segments keep the curve closer to the outline: in 64 the first one turns too.
    let paths = rounded_rectangle(0.05, false);
    assert!(sampled_least_radius(&paths, 64) > 0.0);
    let finer = turn(&paths, &about_z(360.0, 64, 16)).map(|built| poles(&built));
    assert_eq!(finer, Ok(0));
}

#[test]
fn an_open_profile_whose_curve_swings_across_the_axis_at_a_narrow_neck_is_refused() {
    // Three chords of 15 from radius 10 in to a neck at radius 1, up it and out again, in
    // three segments with no sharp corner: the stations are the four points. The ends are
    // their own controls, and the two between are c with 10 + 4c + c = 6, c = -0.8. Half way
    // along the neck the curve lies at (10 + 23c + 23c + 10) / 48 = -0.35, across the axis.
    let neck = |radius: f64, chord: f64| {
        let across = 10.0 - radius;
        let up = (chord * chord - across * across).sqrt();
        assert!(across < chord);
        vec![
            m(10.0, 0.0),
            m(radius, up),
            m(radius, up + chord),
            m(10.0, 2.0 * up + chord),
        ]
    };
    let request = Turn {
        corner_angle: 180.0,
        ..about_z(360.0, 3, 16)
    };
    let narrow = turn(&[neck(1.0, 15.0)], &request).map(|built| poles(&built));
    assert_eq!(narrow, Err(Refused::CurveMeetsAxis));
    // At radius 1.5, with chords of 72.5, the controls are c = (9 - 10) / 5 = -0.2, behind the
    // axis, but the curve comes no nearer than (20 - 46 x 0.2) / 48 = 0.225 to it: it turns.
    let wider = turn(&[neck(1.5, 72.5)], &request).map(|built| poles(&built));
    assert_eq!(wider, Ok(0));
}

#[test]
fn a_span_of_the_curve_is_measured_where_it_comes_nearest() {
    // Controls 1, 0, 0, 1: 1/6 - t/2 + t^2/2, at its least 1/24 = 0.041667 half way, where the
    // two middle controls lie on the axis.
    assert!(!revolve::dips([1.0, 0.0, 0.0, 1.0], 0.0));
    assert!(!revolve::dips([1.0, 0.0, 0.0, 1.0], 0.0416));
    assert!(revolve::dips([1.0, 0.0, 0.0, 1.0], 0.0417));
    // Controls 1, -0.1, -0.1, 1: 1/12 - 0.55 t + 0.55 t^2, -0.054167 half way.
    assert!(revolve::dips([1.0, -0.1, -0.1, 1.0], -0.054));
    assert!(!revolve::dips([1.0, -0.1, -0.1, 1.0], -0.0542));
    // Controls 2.5, -0.5, 0.5, 3.5: 1/6 - t + 2t^2 - t^3/3, from 1/6 at one station to 5/6 at
    // the next, is least where 1 - 4t + t^2 = 0, at t = 2 - sqrt 3: 3.5 - 2 sqrt 3 = 0.035898.
    assert!(!revolve::dips([2.5, -0.5, 0.5, 3.5], 0.0358));
    assert!(revolve::dips([2.5, -0.5, 0.5, 3.5], 0.0359));
    // Controls 0, 1, 2, 3: the line 1 + t, nearest at a station; between them it is not.
    assert!(!revolve::dips([0.0, 1.0, 2.0, 3.0], 1.5));
    // Controls -1, 0, 1, -0.5, a span from a pole: t - 5t^3/12, with no square term. It leaves
    // the pole rising, and its one turn inside, at t = sqrt 0.8, is a highest point, 0.596;
    // it ends at 7/12 = 0.583, so it comes to 0.5 nowhere between its ends.
    assert!(!revolve::dips([-1.0, 0.0, 1.0, -0.5], 0.5));
}
