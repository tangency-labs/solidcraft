//! Expected controls, counts and volumes are worked out by hand in each test.
use super::*;
use std::collections::BTreeMap;

fn p(x: f64, y: f64) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// The sides of the polygon through `corners`, one path each.
pub(super) fn sides(corners: &[Vec3]) -> Vec<Vec<Vec3>> {
    Ring::new(corners.to_vec())
        .edges()
        .map(|(a, b)| vec![*a, *b])
        .collect()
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

pub(super) fn forward(paths: &[Vec<Vec3>]) -> Vec<Path<'_>> {
    polylines(paths, true)
}

fn rectangle() -> Vec<Vec<Vec3>> {
    sides(&[p(0.0, 0.0), p(40.0, 0.0), p(40.0, 30.0), p(0.0, 30.0)])
}

fn settings(segments: usize, corner_angle: f64, caps: bool) -> Extrusion {
    Extrusion {
        distance: 10.0,
        symmetric: false,
        segments,
        layers: 2,
        corner_angle,
        caps,
    }
}

/// The volume the faces enclose when they face outward (the divergence theorem, each face as a
/// fan of triangles).
pub(super) fn volume(cage: &ProfileCage) -> f64 {
    let at = |index: usize| cage.points[index];
    let fan = |face: &Vec<usize>| {
        (1..face.len() - 1)
            .map(|i| at(face[0]).dot(at(face[i]).cross(at(face[i + 1]))))
            .sum::<f64>()
    };
    cage.faces.iter().map(fan).sum::<f64>() / 6.0
}

/// How many edges have a face on one side only. Panics when two faces run along an edge the
/// same way, or more than two share it.
pub(super) fn open_edges(cage: &ProfileCage) -> usize {
    let mut uses = BTreeMap::<(usize, usize), usize>::new();
    for face in &cage.faces {
        assert_eq!(face.len(), 4);
        for (a, b) in Ring::new(face.clone()).edges() {
            *uses.entry((*a, *b)).or_default() += 1;
        }
    }
    assert!(uses.values().all(|count| *count == 1));
    uses.keys()
        .filter(|(a, b)| !uses.contains_key(&(*b, *a)))
        .count()
}

#[test]
fn a_rectangle_with_closed_ends_is_a_creased_box_of_its_volume() {
    let paths = rectangle();
    let cage = extruded(&forward(&paths), None, &settings(14, 30.0, true)).unwrap();
    // 140 mm of outline in fourteen segments is 10 mm each: 4, 3, 4 and 3 a side.
    assert_eq!(cage.around, 14);
    let ring: Vec<Vec3> = [0.0, 10.0, 20.0, 30.0]
        .map(|x| p(x, 0.0))
        .into_iter()
        .chain([0.0, 10.0, 20.0].map(|y| p(40.0, y)))
        .chain([40.0, 30.0, 20.0, 10.0].map(|x| p(x, 30.0)))
        .chain([30.0, 20.0, 10.0].map(|y| p(0.0, y)))
        .collect();
    // Straight sides keep their controls on the outline; the three rings lie at 0, 5 and 10.
    for (layer, z) in [0.0, 5.0, 10.0].into_iter().enumerate() {
        for (index, point) in ring.iter().enumerate() {
            assert!(near(cage.points[layer * 14 + index], *point + Vec3::Z * z));
        }
    }
    // Each cap is a grid of 4 by 3 quads with 3 by 2 controls inside.
    assert_eq!(cage.points.len(), 3 * 14 + 2 * 6);
    assert_eq!(cage.faces.len(), 2 * 14 + 2 * 12);
    // The first control inside the start cap is one cell in from the first corner.
    assert!(near(cage.points[42], p(10.0, 10.0)));
    assert!(near(cage.points[48], Vec3::new(10.0, 10.0, 10.0)));
    assert_eq!(open_edges(&cage), 0);
    assert!((volume(&cage) - 40.0 * 30.0 * 10.0).abs() < 1e-9);
    // Four corner columns over two layers and two rims of fourteen edges.
    assert_eq!(cage.creases.len(), 4 * 2 + 2 * 14);
    for crease in [
        [0, 14],
        [4, 18],
        [21, 35],
        [0, 1],
        [13, 0],
        [28, 29],
        [41, 28],
    ] {
        assert!(cage.creases.contains(&crease), "{crease:?}");
    }
    assert!(!cage.creases.contains(&[1, 15]));
}

#[test]
fn equal_sides_take_equal_numbers_of_segments_and_open_ends_leave_two_rims() {
    let paths = rectangle();
    let cage = extruded(&forward(&paths), None, &settings(16, 30.0, false)).unwrap();
    // Sixteen segments: the 40 mm sides take five of 8 mm, the 30 mm sides three of 10 mm.
    assert!(near(cage.points[1], p(8.0, 0.0)));
    assert!(near(cage.points[5], p(40.0, 0.0)));
    assert!(near(cage.points[6], p(40.0, 10.0)));
    assert!(near(cage.points[8], p(40.0, 30.0)));
    assert!(near(cage.points[13], p(0.0, 30.0)));
    assert_eq!((cage.points.len(), cage.faces.len()), (3 * 16, 2 * 16));
    // Without caps only the corner columns are sharp, and both rims are open.
    assert_eq!(cage.creases.len(), 4 * 2);
    assert_eq!(open_edges(&cage), 2 * 16);
    // An odd number is kept for open ends and raised by one for closed ones.
    let odd = |caps| extruded(&forward(&paths), None, &settings(13, 30.0, caps)).unwrap();
    assert_eq!((odd(false).around, odd(true).around), (13, 14));
}

#[test]
fn a_ring_without_corners_has_controls_whose_curve_passes_through_its_stations() {
    // A regular hexagon of radius 2 read as a smooth outline: its six stations are its
    // vertices. By symmetry the controls are k times the stations, and the two neighbours of a
    // control add up to the control itself (2 cos 60 degrees = 1), so (k + 4 k) / 6 = 1 and
    // k = 1.2.
    let hexagon: Vec<Vec3> = [
        (2.0, 0.0),
        (1.0, 3.0_f64.sqrt()),
        (-1.0, 3.0_f64.sqrt()),
        (-2.0, 0.0),
        (-1.0, -(3.0_f64.sqrt())),
        (1.0, -(3.0_f64.sqrt())),
    ]
    .map(|(x, y)| p(x, y))
    .to_vec();
    let paths = sides(&hexagon);
    let cage = extruded(&forward(&paths), None, &settings(6, 90.0, false)).unwrap();
    for (control, station) in cage.points.iter().zip(&hexagon) {
        assert!(near(*control, *station * 1.2));
    }
    assert!(cage.creases.is_empty());
    // A square read the same way: the neighbours of a control cancel, so 4 k / 6 = 1.
    let square = [p(1.0, 1.0), p(-1.0, 1.0), p(-1.0, -1.0), p(1.0, -1.0)];
    let paths = sides(&square);
    let cage = extruded(&forward(&paths), None, &settings(4, 100.0, false)).unwrap();
    for (control, station) in cage.points.iter().zip(&square) {
        assert!(near(*control, *station * 1.5));
    }
}

#[test]
fn a_span_between_two_corners_is_solved_with_the_corners_fixed() {
    // A straight side from A to B and a side that bends by 53 degrees at M on its way back.
    // With corners above 60 degrees A and B are sharp and M is not. Four segments are two a
    // side; the bent side's middle station is M, and its control c has
    // (B + 4 c + A) / 6 = M: c = (6 (2, 1) - (4, 0) - (0, 0)) / 4 = (2, 1.5). The straight
    // side's middle control stays on it: (6 (2, 0) - (0, 0) - (4, 0)) / 4 = (2, 0).
    let (a, b, m) = (p(0.0, 0.0), p(4.0, 0.0), p(2.0, 1.0));
    let paths = [vec![a, b], vec![b, m, a]];
    let cage = extruded(&forward(&paths), None, &settings(4, 60.0, false)).unwrap();
    let ring = [a, p(2.0, 0.0), b, p(2.0, 1.5)];
    for (control, expected) in cage.points.iter().zip(ring) {
        assert!(near(*control, expected), "{control:?} {expected:?}");
    }
    // The columns at A and B, over two layers.
    assert_eq!(cage.creases, [[0, 4], [2, 6], [4, 8], [6, 10]]);
}

#[test]
fn a_circle_of_sixteen_segments_keeps_its_stations_and_takes_a_square_grid() {
    // A circle of radius 10 as 720 chords: sixteen stations are every 45th vertex. The
    // neighbours of a control add up to 2 cos 22.5 degrees of it, so its radius is
    // 10 * 6 / (4 + 2 cos 22.5 degrees).
    let circle: Vec<Vec3> = (0..=720)
        .map(|step| {
            let (sin, cos) = det::sin_cos(f64::from(step % 720).to_radians() * 0.5);
            p(10.0 * cos, 10.0 * sin)
        })
        .collect();
    let circle = [circle];
    let cage = extruded(&forward(&circle), None, &settings(16, 30.0, true)).unwrap();
    let radius = 60.0 / (4.0 + 2.0 * det::cos(22.5_f64.to_radians()));
    for control in &cage.points[..16] {
        assert!((control.len() - radius).abs() < 1e-9);
    }
    assert!(near(cage.points[0], p(radius, 0.0)));
    // Each cap is a grid of 4 by 4 quads with 3 by 3 controls inside.
    assert_eq!(cage.points.len(), 3 * 16 + 2 * 9);
    assert_eq!(cage.faces.len(), 2 * 16 + 2 * 16);
    assert_eq!(open_edges(&cage), 0);
    assert_eq!(cage.creases.len(), 2 * 16);
    // A circle of 100 chords, where most stations fall between two samples and no two turn by
    // quite the same angle, takes the same square grid: none of them is a corner.
    let coarse: Vec<Vec3> = (0..=100)
        .map(|step| {
            let (sin, cos) = det::sin_cos(f64::from(step % 100) * std::f64::consts::TAU / 100.0);
            p(10.0 * cos, 10.0 * sin)
        })
        .collect();
    let coarse = [coarse];
    let cage = extruded(&forward(&coarse), None, &settings(16, 30.0, true)).unwrap();
    assert_eq!(cage.points.len(), 3 * 16 + 2 * 9);
    assert_eq!(open_edges(&cage), 0);
}

#[test]
fn the_faces_point_outward_whichever_way_the_profile_runs_and_goes() {
    let mut paths = rectangle();
    paths.reverse();
    let backward = polylines(&paths, false);
    let z_range = |cage: &ProfileCage| {
        let z = cage.points.iter().map(|point| point.z);
        [
            z.clone().fold(f64::MAX, f64::min),
            z.fold(f64::MIN, f64::max),
        ]
    };
    // Run clockwise about +Z, the chain's own normal is -Z.
    let own = extruded(&backward, None, &settings(14, 30.0, true)).unwrap();
    assert_eq!(z_range(&own), [-10.0, 0.0]);
    assert!((volume(&own) - 12_000.0).abs() < 1e-9);
    // A sketch plane's normal decides instead when it is given.
    let toward = extruded(&backward, Some(Vec3::Z), &settings(14, 30.0, true)).unwrap();
    assert_eq!(z_range(&toward), [0.0, 10.0]);
    assert!((volume(&toward) - 12_000.0).abs() < 1e-9);
    let mut both = settings(14, 30.0, true);
    (both.distance, both.symmetric) = (-10.0, true);
    let cage = extruded(&backward, Some(Vec3::Z), &both).unwrap();
    assert_eq!(z_range(&cage), [-5.0, 5.0]);
    assert_eq!(open_edges(&cage), 0);
    assert!((volume(&cage) - 12_000.0).abs() < 1e-9);
    // The rings run from the start of the distance to its end.
    assert_eq!((cage.points[0].z, cage.points[28].z), (5.0, -5.0));
}

/// Whether every face is a flat quad without a corner that turns back.
fn convex_quads(cage: &ProfileCage) -> bool {
    cage.faces.iter().all(|face| {
        let at: Vec<Vec3> = face.iter().map(|&index| cage.points[index]).collect();
        let normal = (at[2] - at[0]).cross(at[3] - at[1]);
        face.len() == 4
            && (0..4).all(|corner| {
                let (before, here, after) =
                    (at[(corner + 3) % 4], at[corner], at[(corner + 1) % 4]);
                (here - before).cross(after - here).dot(normal) > -1e-12
            })
    })
}

/// The controls of the first ring that are a corner of the grid on that end: each is in one
/// of its quads only. `layers` is the number of layers the cage was made with.
fn grid_corners(cage: &ProfileCage, layers: usize) -> Vec<Vec3> {
    let sides = layers * cage.around;
    let cap = &cage.faces[sides..sides + (cage.faces.len() - sides) / 2];
    (0..cage.around)
        .filter(|control| cap.iter().filter(|face| face.contains(control)).count() == 1)
        .map(|control| cage.points[control])
        .collect()
}

#[test]
fn the_grid_of_an_end_has_its_corners_where_the_outline_turns() {
    // A slot: a 40 by 16 rectangle between two half circles of radius 8, without a sharp
    // corner. The corners of a square grid would lie on its straight sides, where the quad at
    // a corner is a triangle; the grid taken has all four on the half circles or at their ends.
    let arc = |centre: f64, from: f64| -> Vec<Vec3> {
        (0..=180)
            .map(|step| {
                let (sin, cos) = det::sin_cos((from + f64::from(step)).to_radians());
                p(centre + 8.0 * cos, 8.0 + 8.0 * sin)
            })
            .collect()
    };
    let slot = [
        vec![p(0.0, 0.0), p(40.0, 0.0)],
        arc(40.0, -90.0),
        vec![p(40.0, 16.0), p(0.0, 16.0)],
        arc(0.0, 90.0),
    ];
    for segments in [16, 24, 32] {
        let cage = extruded(&forward(&slot), None, &settings(segments, 30.0, true)).unwrap();
        assert!(convex_quads(&cage));
        assert_eq!(open_edges(&cage), 0);
        let corners = grid_corners(&cage, 2);
        assert_eq!(corners.len(), 4);
        assert!(
            corners
                .iter()
                .all(|corner| corner.x < 1.0 || corner.x > 39.0)
        );
    }
    // A quadrilateral of 1162.5 mm2 whose opposite sides take unequal numbers of segments, so
    // that no grid has all its corners on the outline's. The grid tried first folds; a later
    // one closes the ends with convex quads.
    let outline = sides(&[p(0.0, 0.0), p(50.0, 0.0), p(40.0, 25.0), p(5.0, 30.0)]);
    let cage = extruded(&forward(&outline), None, &settings(24, 30.0, true)).unwrap();
    assert!(convex_quads(&cage));
    assert_eq!(open_edges(&cage), 0);
    assert!((volume(&cage) - 11625.0).abs() < 1e-9);
}

#[test]
fn closed_ends_are_refused_where_no_grid_fills_the_outline() {
    let closed = |outline: &[(f64, f64)], segments: usize, corner_angle: f64, caps: bool| {
        let paths = sides(&outline.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>());
        extruded(
            &forward(&paths),
            None,
            &settings(segments, corner_angle, caps),
        )
        .map(|cage| (cage.points.len(), cage.faces.len()))
    };
    // An arrowhead whose corner at (3, 5) turns inward, a plus sign of five unit squares and an
    // L of two rectangles: each has a sharp corner that turns inward, whatever the segments.
    let dart = [(0.0, 0.0), (10.0, 5.0), (0.0, 10.0), (3.0, 5.0)];
    assert_eq!(closed(&dart, 4, 30.0, true), Err(Refused::InwardCorner));
    assert_eq!(closed(&dart, 4, 30.0, false), Ok((3 * 4, 2 * 4)));
    let plus = [
        (1.0, 0.0),
        (2.0, 0.0),
        (2.0, 1.0),
        (3.0, 1.0),
        (3.0, 2.0),
        (2.0, 2.0),
        (2.0, 3.0),
        (1.0, 3.0),
        (1.0, 2.0),
        (0.0, 2.0),
        (0.0, 1.0),
        (1.0, 1.0),
    ];
    assert_eq!(closed(&plus, 12, 30.0, true), Err(Refused::InwardCorner));
    assert_eq!(closed(&plus, 12, 30.0, false), Ok((3 * 12, 2 * 12)));
    let l_shape = [
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 10.0),
        (10.0, 10.0),
        (10.0, 30.0),
        (0.0, 30.0),
    ];
    for segments in [12, 16, 24, 32] {
        assert_eq!(
            closed(&l_shape, segments, 30.0, true),
            Err(Refused::InwardCorner)
        );
    }
    // The arrowhead read without a sharp corner (none turns by more than 180 degrees). A ring
    // of four controls is the centre (3.25, 5) of its stations plus 1.5 times what turns once
    // round, (0, -5), (3.5, 0), (0, 5), (-3.5, 0), plus 3 times what alternates, (-3.25, 0) and
    // (3.25, 0): the controls (-6.5, -2.5), (18.25, 5), (-6.5, 12.5) and (7.75, 5). The last
    // still lies inside the other three, and the only grid of four controls is that quad.
    assert_eq!(closed(&dart, 4, 180.0, true), Err(Refused::Cap));
    assert_eq!(closed(&dart, 4, 180.0, false), Ok((3 * 4, 2 * 4)));
    // A ring with an odd number of controls has no grid; four controls are one quad.
    let pentagon =
        [(0.0, 0.0), (2.0, 0.0), (3.0, 2.0), (1.0, 3.0), (-1.0, 2.0)].map(|(x, y)| p(x, y));
    assert!(cap::grid(&pentagon, Vec3::Z).is_none());
    let quad = cap::grid(&pentagon[..4], Vec3::Z).unwrap();
    assert_eq!((quad.points.len(), quad.faces), (0, vec![[0, 1, 2, 3]]));
    // Four controls out and back along one line turn nowhere against the ring and enclose
    // nothing.
    let line = [p(0.0, 0.0), p(1.0, 0.0), p(2.0, 0.0), p(1.0, 0.0)];
    assert!(cap::grid(&line, Vec3::Z).is_none());
}

#[test]
fn refusals_say_what_is_wrong_with_the_settings_or_the_source() {
    let paths = rectangle();
    let with = |change: &dyn Fn(&mut Extrusion)| {
        let mut extrusion = settings(14, 30.0, true);
        change(&mut extrusion);
        extruded(&forward(&paths), None, &extrusion).map(|cage| cage.around)
    };
    assert_eq!(with(&|_| ()), Ok(14));
    for change in [
        (&|e: &mut Extrusion| e.distance = 0.0) as &dyn Fn(&mut Extrusion),
        &|e: &mut Extrusion| e.distance = f64::NAN,
        &|e: &mut Extrusion| e.distance = -10_001.0,
        &|e: &mut Extrusion| e.segments = 2,
        &|e: &mut Extrusion| e.segments = MAX_SEGMENTS + 1,
        &|e: &mut Extrusion| e.layers = 0,
        &|e: &mut Extrusion| e.layers = MAX_LAYERS + 1,
        &|e: &mut Extrusion| e.corner_angle = 0.5,
        &|e: &mut Extrusion| e.corner_angle = f64::NAN,
    ] {
        assert_eq!(with(change), Err(Refused::Settings));
    }
    // Four corners need four segments; closed ends would raise three to four.
    let three = |e: &mut Extrusion| (e.segments, e.caps) = (3, false);
    assert_eq!(with(&three), Err(Refused::Corners(4)));
    let refusal = |paths: &[Vec<Vec3>]| {
        extruded(&forward(paths), None, &settings(8, 30.0, true)).map(|cage| cage.around)
    };
    assert_eq!(refusal(&[]), Err(Refused::Source));
    assert_eq!(refusal(&[vec![p(0.0, 0.0)]]), Err(Refused::Source));
    let far = vec![p(0.0, 0.0), p(1e6, 0.0), p(0.0, 1.0), p(0.0, 0.0)];
    assert_eq!(refusal(&[far]), Err(Refused::Source));
    let nan = vec![p(0.0, 0.0), p(f64::NAN, 0.0), p(0.0, 1.0), p(0.0, 0.0)];
    assert_eq!(refusal(&[nan]), Err(Refused::Source));
    // Three sides of the rectangle, and four of which the second starts 1 mm from the end of
    // the first.
    assert_eq!(refusal(&paths[..3]), Err(Refused::Open));
    assert_eq!(refusal(&paths[..1]), Err(Refused::Open));
    let mut apart = paths.clone();
    apart[1][0] = p(40.0, 1.0);
    assert_eq!(refusal(&apart), Err(Refused::Open));
    // Out along a line and back within a billionth of a millimetre of it (2e-9 mm2 inside 8 mm
    // of outline), and a corner lifted out of the plane.
    let line = [
        vec![p(0.0, 0.0), p(4.0, 0.0)],
        vec![p(4.0, 0.0), p(2.0, 1e-9), p(0.0, 0.0)],
    ];
    assert_eq!(refusal(&line), Err(Refused::NotFlat));
    let lifted = sides(&[
        p(0.0, 0.0),
        p(40.0, 0.0),
        Vec3::new(40.0, 30.0, 1.0),
        p(0.0, 30.0),
    ]);
    assert_eq!(refusal(&lifted), Err(Refused::NotFlat));
    // A sliver whose short sides are below the least distance between two stations.
    let sliver = sides(&[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 8e-8), p(0.0, 8e-8)]);
    assert_eq!(refusal(&sliver), Err(Refused::Crowded));
}

/// The corners of a regular octagon of radius 10 from (10, 0), anticlockwise, and the first
/// again: a circle as eight chords that turn by 45 degrees each.
fn octagon() -> Vec<Vec3> {
    (0..=8)
        .map(|step| {
            let (sin, cos) = det::sin_cos(f64::from(step % 8 * 45).to_radians());
            p(10.0 * cos, 10.0 * sin)
        })
        .collect()
}

#[test]
fn a_profile_has_corners_only_where_the_directions_of_two_pieces_differ() {
    let (up, down) = (p(0.0, 1.0), p(0.0, -1.0));
    let (right, left) = (p(1.0, 0.0), p(-1.0, 0.0));
    let points = octagon();
    let open = |paths: &[Path], corner_angle: f64| {
        extruded(paths, None, &settings(8, corner_angle, false))
    };
    // Eight stations on a circle: the neighbours of a control add up to 2 cos 45 degrees of
    // it, so the controls lie at 10 * 6 / (4 + 2 cos 45 degrees) from the centre.
    let radius = 60.0 / (4.0 + 2.0_f64.sqrt());
    let round = |cage: &ProfileCage| {
        let from_centre = |control: &Vec3| p(control.x, control.y).len();
        cage.creases.is_empty()
            && cage
                .points
                .iter()
                .all(|control| (from_centre(control) - radius).abs() < 1e-9)
    };
    // One smooth piece that ends as it starts, heading up at (10, 0). No chord is a corner,
    // even with corners above 1 degree.
    let whole = [Piece {
        last: 8,
        tangents: [up, up],
    }];
    let circle = Path {
        points: &points,
        pieces: &whole,
        tolerance: 0.0,
        forward: true,
    };
    assert!(round(&open(&[circle], 1.0).unwrap()));
    // Where a piece gives no direction, its first and last chords are its directions: they
    // differ by 45 degrees at (10, 0), the one corner, sharp over the two layers.
    let unknown = [Piece {
        last: 8,
        tangents: [Vec3::ZERO; 2],
    }];
    let undirected = Path {
        pieces: &unknown,
        tolerance: 0.0,
        ..circle
    };
    assert_eq!(
        open(&[undirected], 30.0).unwrap().creases,
        [[0, 8], [8, 16]]
    );
    assert!(round(&open(&[undirected], 50.0).unwrap()));
    // As a polyline it has eight corners of 45 degrees, which are its controls.
    let polyline = Path {
        pieces: &[],
        tolerance: 0.0,
        ..circle
    };
    let cage = open(&[polyline], 30.0).unwrap();
    assert_eq!(cage.creases.len(), 8 * 2);
    for (control, corner) in cage.points.iter().zip(&points[..8]) {
        assert!(near(*control, *corner));
    }
    assert!(round(&open(&[polyline], 50.0).unwrap()));
    // Two pieces that meet at (-10, 0) heading down. Then two half circles as two curves, the
    // lower one stored clockwise from (10, 0) and read backward: a quarter that leaves heading
    // down and arrives at (0, -10) heading left, and one that goes on to arrive heading up.
    let upper_half = Piece {
        last: 4,
        tangents: [up, down],
    };
    let halves = [
        upper_half,
        Piece {
            last: 8,
            tangents: [down, up],
        },
    ];
    let two_pieces = Path {
        pieces: &halves,
        tolerance: 0.0,
        ..circle
    };
    assert!(round(&open(&[two_pieces], 1.0).unwrap()));
    let upper = Path {
        points: &points[..5],
        pieces: &[upper_half],
        tolerance: 0.0,
        forward: true,
    };
    let clockwise: Vec<Vec3> = points[4..].iter().rev().copied().collect();
    let quarters = [
        Piece {
            last: 2,
            tangents: [down, left],
        },
        Piece {
            last: 4,
            tangents: [left, up],
        },
    ];
    let lower = Path {
        points: &clockwise,
        pieces: &quarters,
        tolerance: 0.0,
        forward: false,
    };
    assert!(round(&open(&[upper, lower], 1.0).unwrap()));
    // The upper half circle closed by a straight side: it arrives at (-10, 0) heading down
    // and leaves to the right, and arrives at (10, 0) heading right and leaves up. Those are
    // the two corners, of 90 degrees; the chords of the half circle turn by 45 degrees and
    // are none. The half circle's four chords are 30.6 mm and take five of eight segments.
    let straight = [p(-10.0, 0.0), p(10.0, 0.0)];
    let side = Path {
        points: &straight,
        pieces: &[],
        tolerance: 0.0,
        forward: true,
    };
    let lens = open(&[upper, side], 30.0).unwrap();
    assert_eq!(lens.creases, [[0, 8], [5, 13], [8, 16], [13, 21]]);
    assert!(near(lens.points[0], p(10.0, 0.0)) && near(lens.points[5], p(-10.0, 0.0)));
    assert!(matches!(open(&[upper, side], 91.0), Ok(cage) if cage.creases.is_empty()));
    // The same outline as one curve of two pieces.
    let mut outline = points[..5].to_vec();
    outline.push(p(10.0, 0.0));
    let kinked = [
        upper_half,
        Piece {
            last: 5,
            tangents: [right, right],
        },
    ];
    let one_curve = |pieces| Path {
        points: &outline,
        pieces,
        tolerance: 0.0,
        forward: true,
    };
    assert_eq!(open(&[one_curve(&kinked)], 30.0).unwrap(), lens);
    // Pieces that do not match the samples: one past the last sample, none that reaches it,
    // one without a sample of its own, and a direction that is no number.
    let past = Piece {
        last: 6,
        ..kinked[1]
    };
    let nowhere = Piece {
        tangents: [right, p(f64::NAN, 0.0)],
        ..kinked[1]
    };
    for wrong in [
        &[upper_half, past][..],
        &[upper_half],
        &[upper_half, upper_half, kinked[1]],
        &[upper_half, nowhere],
    ] {
        assert_eq!(
            open(&[one_curve(wrong)], 30.0).map(|cage| cage.around),
            Err(Refused::Source)
        );
    }
}

#[test]
fn a_sketch_curve_is_sampled_piece_by_piece_within_the_tolerance() {
    // On a plane through (1, 2, 3) whose x is +X and whose y is +Z: a line from (0, 0) to
    // (10, 0), then a quarter circle of radius 10 about (10, 10) up to (20, 10).
    let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let plane = Plane {
        origin: Vec3::new(1.0, 2.0, 3.0),
        x,
        y: z,
    };
    let line = Seg2::Line {
        a: Vec2::new(0.0, 0.0),
        b: Vec2::new(10.0, 0.0),
    };
    let quarter = Seg2::Arc {
        center: Vec2::new(10.0, 10.0),
        radius: 10.0,
        start: -std::f64::consts::FRAC_PI_2,
        sweep: std::f64::consts::FRAC_PI_2,
    };
    let curve = Sampled::on_plane(&[line, quarter], &plane, 0.001, 58).unwrap();
    // A chord within 0.001 mm of a circle of radius 10 spans 2 acos(1 - 0.0001) = 0.0282845:
    // a quarter turn is 55.5 of them, so 56 chords, each 0.00098 mm from the arc at most.
    assert_eq!(curve.points.len(), 2 + 56);
    // One point fewer than that is refused, before the arc is sampled.
    assert_eq!(Sampled::on_plane(&[line, quarter], &plane, 0.001, 57), None);
    // The chords of the arc lie up to the tolerance from it, and those of a line on it.
    assert_eq!(curve.tolerance, 0.001);
    let straight = Sampled::on_plane(&[line], &plane, 0.001, 2).unwrap();
    assert_eq!((straight.points.len(), straight.tolerance), (2, 0.0));
    let pieces = [
        Piece {
            last: 1,
            tangents: [x, x],
        },
        Piece {
            last: 57,
            tangents: [x, z],
        },
    ];
    assert_eq!(curve.pieces.len(), 2);
    for (piece, expected) in curve.pieces.iter().zip(pieces) {
        assert_eq!(piece.last, expected.last);
        assert!(near(piece.tangents[0], expected.tangents[0]));
        assert!(near(piece.tangents[1], expected.tangents[1]));
    }
    assert!(near(curve.points[0], Vec3::new(1.0, 2.0, 3.0)));
    assert!(near(curve.points[1], Vec3::new(11.0, 2.0, 3.0)));
    assert!(near(curve.points[57], Vec3::new(21.0, 2.0, 13.0)));
    // Half way round, at 45 degrees below the centre's level.
    let half = 10.0 * 0.5_f64.sqrt();
    assert!(near(
        curve.points[29],
        Vec3::new(11.0 + half, 2.0, 13.0 - half)
    ));
    for sample in &curve.points[1..] {
        assert!((sample.dist(Vec3::new(11.0, 2.0, 13.0)) - 10.0).abs() < 1e-9);
    }
    // A quarter of an ellipse of 400 x 240 mm and of one of 50 x 3 mm, each a conic of weight
    // cos 45 degrees: the middle of every chord lies within the tolerance of the ellipse. How
    // far, to first order: what the ellipse's equation misses 1 by over its gradient there.
    for (a, b) in [(200.0, 120.0), (25.0, 1.5)] {
        let quarter = Seg2::Conic {
            a: Vec2::new(a, 0.0),
            apex: Vec2::new(a, b),
            b: Vec2::new(0.0, b),
            w: std::f64::consts::FRAC_1_SQRT_2,
        };
        let curve = Sampled::on_plane(&[quarter], &Plane::XY, 0.001, MAX_SOURCE_POINTS).unwrap();
        let mut worst = 0.0_f64;
        for pair in curve.points.windows(2) {
            let middle = (pair[0] + pair[1]) * 0.5;
            let square = |v: f64| v * v;
            let miss = square(middle.x / a) + square(middle.y / b) - 1.0;
            let gradient = 2.0 * (square(middle.x / (a * a)) + square(middle.y / (b * b))).sqrt();
            worst = worst.max(miss.abs() / gradient);
        }
        assert!(
            worst < 0.001,
            "{a} x {b}: {worst} with {}",
            curve.points.len()
        );
    }
    // A full circle of radius 10 km takes 6.2832 / (2 sqrt(2 * 1e-10)) = 222144 chords, more
    // than a profile has points.
    let huge = Seg2::Arc {
        center: Vec2::new(0.0, 0.0),
        radius: 1e7,
        start: 0.0,
        sweep: std::f64::consts::TAU,
    };
    assert_eq!(
        Sampled::on_plane(&[huge], &plane, 0.001, MAX_SOURCE_POINTS),
        None
    );
    // A repeated sample is dropped, and a piece without length is none.
    let mut curve = Sampled::default();
    curve.push([p(0.0, 0.0), p(0.0, 0.0), p(1.0, 0.0)], [x, x]);
    curve.push([p(1.0, 0.0), p(1.0, 0.0)], [z, z]);
    curve.push([p(1.0, 0.0), p(1.0, 2.0)], [z, z]);
    assert_eq!(curve.points, [p(0.0, 0.0), p(1.0, 0.0), p(1.0, 2.0)]);
    assert_eq!(
        curve
            .pieces
            .iter()
            .map(|piece| piece.last)
            .collect::<Vec<_>>(),
        [1, 2]
    );
}

#[test]
fn a_curve_in_space_is_sampled_span_by_span_within_the_tolerance() {
    use crate::bezier::{HPoint, SpaceBezier};
    use crate::path::PathSpan;
    let bezier = |ctrl: &[(f64, f64, f64)]| {
        let weighted: Vec<HPoint> = ctrl
            .iter()
            .map(|&(x, y, w)| HPoint::weighted(p(x, y), w))
            .collect();
        PathSpan::Bezier(SpaceBezier::new(&weighted).unwrap())
    };
    // The parabola y = x2 from 0 to 1 as a span of degree 2. Over a step h of x its middle
    // control lies h2 / 2 below the chord, which rises by the sum s of its ends' x: that is
    // h2 / 2 / sqrt(1 + s2) from it. Halved to h = 1/16 that is 0.00195 / sqrt(1 + s2), within
    // 0.001 from s = 27/16 on, so for the last three steps; the first 13 are halved once
    // more, to 0.00049 below the chord. 3 + 26 chords.
    let parabola = bezier(&[(0.0, 0.0, 1.0), (0.5, 0.0, 1.0), (1.0, 1.0, 1.0)]);
    let curve = Sampled::along(&[parabola], 0.001, 30).unwrap();
    assert_eq!(curve.points.len(), 30);
    for (index, point) in curve.points.iter().enumerate() {
        let x = if index < 26 {
            index as f64 / 32.0
        } else {
            (index - 13) as f64 / 16.0
        };
        assert!(near(*point, p(x, x * x)), "{index}: {point:?}");
    }
    // It leaves along +X and arrives along (1, 2).
    let [leaves, arrives] = curve.pieces[0].tangents;
    assert!(near(leaves, p(1.0, 0.0)) && near(arrives, p(0.2_f64.sqrt(), 0.8_f64.sqrt())));
    assert_eq!(Sampled::along(&[parabola], 0.001, 29), None);
    // A line, a quarter circle of radius 10 about (10, 10) in 56 chords (as in a sketch), and
    // a span of an edge with a corner at each end: a piece each, with its own directions.
    let line = PathSpan::Line {
        a: p(0.0, 0.0),
        b: p(10.0, 0.0),
    };
    let quarter = PathSpan::Arc {
        a: p(10.0, 0.0),
        center: p(10.0, 10.0),
        axis: Vec3::new(0.0, 0.0, 2.0),
        angle: std::f64::consts::FRAC_PI_2,
    };
    let bent = bezier(&[(20.0, 10.0, 1.0), (14.0, 10.0, 1.0), (14.0, 16.0, 1.0)]);
    // The line and the arc take 2 + 56 points and no fewer; a line's chord lies on it.
    let arc = Sampled::along(&[line, quarter], 0.001, 58).unwrap();
    assert_eq!((arc.points.len(), arc.tolerance), (58, 0.001));
    assert_eq!(Sampled::along(&[line, quarter], 0.001, 57), None);
    assert_eq!(Sampled::along(&[line], 0.001, 2).unwrap().tolerance, 0.0);
    let curve = Sampled::along(&[line, quarter, bent], 0.001, MAX_SOURCE_POINTS).unwrap();
    let lasts: Vec<usize> = curve.pieces.iter().map(|piece| piece.last).collect();
    assert_eq!(lasts[..2], [1, 57]);
    assert_eq!(lasts.len(), 3);
    let half = 10.0 * 0.5_f64.sqrt();
    assert!(near(curve.points[29], p(10.0 + half, 10.0 - half)));
    assert!(near(curve.points[57], p(20.0, 10.0)));
    let directions: Vec<[Vec3; 2]> = curve.pieces.iter().map(|piece| piece.tangents).collect();
    let (right, up, left) = (p(1.0, 0.0), p(0.0, 1.0), p(-1.0, 0.0));
    for (piece, expected) in directions
        .iter()
        .zip([[right, right], [right, up], [left, up]])
    {
        assert!(near(piece[0], expected[0]) && near(piece[1], expected[1]));
    }
    // A quarter of the ellipse of 400 x 240 mm as an edge has it: a span of degree 2 whose
    // middle control weighs cos 45 degrees. Its samples lie on the ellipse, and the middle of
    // every chord within the tolerance of it.
    let (a, b) = (200.0, 120.0);
    let weight = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = bezier(&[(a, 0.0, 1.0), (a, b, weight), (0.0, b, 1.0)]);
    let curve = Sampled::along(&[quarter], 0.001, MAX_SOURCE_POINTS).unwrap();
    let square = |v: f64| v * v;
    let miss = |point: Vec3| {
        let gradient = 2.0 * (square(point.x / (a * a)) + square(point.y / (b * b))).sqrt();
        (square(point.x / a) + square(point.y / b) - 1.0).abs() / gradient
    };
    assert!(curve.points.len() > 64);
    for pair in curve.points.windows(2) {
        assert!(miss(pair[0]) < 1e-9 && miss(pair[1]) < 1e-9);
        assert!(miss((pair[0] + pair[1]) * 0.5) < 0.001);
    }
    // A full circle smaller than the tolerance is the two chords of its halves.
    let dot = PathSpan::Arc {
        a: p(1e-4, 0.0),
        center: p(0.0, 0.0),
        axis: Vec3::new(0.0, 0.0, 1.0),
        angle: std::f64::consts::TAU,
    };
    let curve = Sampled::along(&[dot], 0.001, MAX_SOURCE_POINTS).unwrap();
    assert_eq!(curve.points.len(), 3);
    assert!(near(curve.points[1], p(-1e-4, 0.0)));
    // An arc about no axis does not evaluate.
    let flat = PathSpan::Arc {
        a: p(1.0, 0.0),
        center: p(0.0, 0.0),
        axis: Vec3::ZERO,
        angle: 1.0,
    };
    assert_eq!(Sampled::along(&[flat], 0.001, MAX_SOURCE_POINTS), None);
}

/// The lower half of the circle of radius 10 about (0, `height`) from (10, `height`) to
/// (-10, `height`) in `chords` chords, and the outline round it whose side from (-20, 0) to
/// (20, 0) passes under it. With `bump` that side lies at -`height` instead and rises to the
/// half circle in its mirror image, the upper half of the circle about (0, -`height`). The
/// chords lie up to `tolerance` from the half circles. Extruded with open ends.
fn dipping(height: f64, chords: usize, tolerance: f64, bump: bool) -> Result<usize, Refused> {
    let half = |sign: f64| -> Vec<Vec3> {
        (0..=chords)
            .map(|step| {
                let angle = std::f64::consts::PI * step as f64 / chords as f64;
                let (sin, cos) = det::sin_cos(angle);
                p(sign * 10.0 * cos, sign * (height - 10.0 * sin))
            })
            .collect()
    };
    let arc = half(1.0);
    let floor = if bump { -height } else { 0.0 };
    let mut around = vec![p(-10.0, height), p(-20.0, height), p(-20.0, floor)];
    if bump {
        around.extend(half(-1.0));
    }
    around.extend([p(20.0, floor), p(20.0, height), p(10.0, height)]);
    let down = p(0.0, -1.0);
    let piece = Piece {
        last: chords,
        tangents: [down, -down],
    };
    let paths = [
        Path {
            points: &arc,
            pieces: std::slice::from_ref(&piece),
            tolerance,
            forward: true,
        },
        Path {
            points: &around,
            pieces: &[],
            tolerance,
            forward: true,
        },
    ];
    extruded(&paths, None, &settings(24, 30.0, false)).map(|cage| cage.around)
}

#[test]
fn a_curve_that_touches_another_part_is_refused_wherever_its_samples_fall() {
    // A half circle that touches the side under it at (0, 0). In 16 chords it has a sample
    // there; in 15 its lowest chord passes 10 (1 - cos 6 degrees) = 0.0548 above the side.
    // Both are within 0.06 of the half circle, and both are refused as its samples.
    assert_eq!(dipping(10.0, 16, 0.06, false), Err(Refused::MeetsItself));
    assert_eq!(dipping(10.0, 15, 0.06, false), Err(Refused::MeetsItself));
    // Taken as the profile themselves, the 15 chords touch nothing.
    assert_eq!(dipping(10.0, 15, 0.0, false), Ok(24));
    // Two half circles that touch at (0, 0), each in 15 chords: the two chords nearest to it
    // are twice 0.0548 apart, and each within 0.06 of its half circle.
    assert_eq!(dipping(10.0, 15, 0.06, true), Err(Refused::MeetsItself));
    // A quarter of a millimetre higher, more than four times the 0.06, the half circle is
    // clear of the side however it is sampled, and half a millimetre clear of its mirror image.
    assert_eq!(dipping(10.25, 16, 0.06, false), Ok(24));
    assert_eq!(dipping(10.25, 15, 0.06, false), Ok(24));
    assert_eq!(dipping(10.25, 15, 0.06, true), Ok(24));
}

/// A lens between (-`half`, 0) and (`half`, 0) of two arcs of radius `radius`, each in
/// `chords` chords up to `tolerance` from it, extruded with open ends.
fn lens(half: f64, radius: f64, chords: usize, tolerance: f64) -> Result<usize, Refused> {
    let reach = det::asin(half / radius);
    let drop = (radius * radius - half * half).sqrt();
    // The lower arc from the left tip to the right one about (0, drop), the upper one back.
    let arc = |sign: f64| -> Vec<Vec3> {
        (0..=chords)
            .map(|step| {
                let angle = reach * (2.0 * step as f64 / chords as f64 - 1.0);
                let (sin, cos) = det::sin_cos(angle);
                p(sign * radius * sin, sign * (drop - radius * cos))
            })
            .collect()
    };
    let (lower, upper) = (arc(1.0), arc(-1.0));
    let (sin, cos) = det::sin_cos(reach);
    let pieces = |sign: f64| Piece {
        last: chords,
        tangents: [p(sign * cos, -sign * sin), p(sign * cos, sign * sin)],
    };
    let (below, above) = (pieces(1.0), pieces(-1.0));
    let side = |points, piece| Path {
        points,
        pieces: std::slice::from_ref(piece),
        tolerance,
        forward: true,
    };
    let paths = [side(&lower, &below), side(&upper, &above)];
    extruded(&paths, None, &settings(24, 5.0, false)).map(|cage| cage.around)
}

#[test]
fn a_thin_tip_and_a_thin_profile_are_not_a_curve_that_touches_another_part() {
    // Arcs of radius 100 between tips 20 apart meet at 2 asin 0.1 = 11.5 degrees and are 1 mm
    // apart in the middle. In 16 chords of 1.25 mm each, the first chord of one and the second
    // of the other are 1.25 sin 11.5 degrees = 0.25 mm apart, within twice a tolerance of 0.15:
    // the two sides of a tip, between which the profile is that thin.
    assert_eq!(lens(10.0, 100.0, 16, 0.15), Ok(24));
    assert_eq!(lens(10.0, 100.0, 16, 0.0), Ok(24));
    // Arcs of radius 4000 between tips 40 apart meet at 0.57 degrees and are 0.1 mm apart in
    // the middle: every chord of one is within 0.3 of the other, from tip to tip.
    assert_eq!(lens(20.0, 4000.0, 16, 0.15), Ok(24));
    assert_eq!(lens(20.0, 4000.0, 16, 0.001), Ok(24));
}

/// A tip at (0, 0) whose one side runs along y = 0 to (30, 0) and whose other side passes
/// through (10, 0.6) and (20, 0.6) to (30, `mouth`), each in three chords, and the triangle
/// through (40, 10) and (40, -10) that closes it. The chords lie up to 0.15 from their curves.
fn wavering_tip(mouth: f64) -> Result<usize, Refused> {
    let corners = [
        (0.0, 0.0),
        (10.0, 0.6),
        (20.0, 0.6),
        (30.0, mouth),
        (40.0, 10.0),
        (40.0, -10.0),
        (30.0, 0.0),
        (20.0, 0.0),
        (10.0, 0.0),
        (0.0, 0.0),
    ];
    let points: Vec<Vec3> = corners.iter().map(|&(x, y)| p(x, y)).collect();
    let paths = [Path {
        points: &points,
        pieces: &[],
        tolerance: 0.15,
        forward: true,
    }];
    extruded(&paths, None, &settings(24, 30.0, false)).map(|cage| cage.around)
}

#[test]
fn a_tip_is_followed_to_its_point_where_its_chords_waver() {
    // The two sides of the tip are 0.25 apart at x = 30, within twice 0.15, and 0.6 apart at
    // x = 10 and 20: within six times 0.15, as far as chords 0.15 from two curves that are
    // 0.3 apart or closer can be. The tip is thin from there to its point.
    assert_eq!(wavering_tip(0.25), Ok(24));
    // The triangle beyond is not: its two sides from the tip's mouth touch there, and no
    // tip joins them.
    let pinched = [
        (0.0, 0.0),
        (20.0, 10.0),
        (30.0, 0.25),
        (40.0, 10.0),
        (40.0, -10.0),
        (30.0, 0.0),
        (20.0, -10.0),
    ];
    let points: Vec<Vec3> = pinched
        .iter()
        .chain(pinched.first())
        .map(|&(x, y)| p(x, y))
        .collect();
    let paths = [Path {
        points: &points,
        pieces: &[],
        tolerance: 0.15,
        forward: true,
    }];
    let cage = extruded(&paths, None, &settings(24, 30.0, false));
    assert_eq!(cage.map(|cage| cage.around), Err(Refused::MeetsItself));
}

#[test]
fn a_profile_that_crosses_or_touches_itself_is_refused_with_open_and_with_closed_ends() {
    let extrude = |outline: &[(f64, f64)], caps: bool| {
        let paths = sides(&outline.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>());
        extruded(&forward(&paths), None, &settings(12, 30.0, caps)).map(|cage| cage.around)
    };
    // A bow tie whose second and fourth sides cross at (120/7, 80/7), a pentagram, a corner
    // that lies on another side, and two triangles that share a corner.
    let star = [0.0, 1.0, 2.0, 3.0, 4.0].map(|k: f64| {
        let (sin, cos) = det::sin_cos(0.8 * std::f64::consts::PI * k);
        (20.0 * cos, 20.0 * sin)
    });
    let on_a_side = |height: f64| {
        [
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 3.0),
            (2.0, height),
            (0.0, 3.0),
        ]
    };
    for outline in [
        &[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0), (30.0, 20.0)][..],
        &star,
        &on_a_side(0.0),
        // Within the distance at which two curves join.
        &on_a_side(5e-8),
        &[
            (0.0, 0.0),
            (2.0, -1.0),
            (2.0, 1.0),
            (0.0, 0.0),
            (-2.0, 1.0),
            (-2.0, -1.0),
        ],
    ] {
        for caps in [false, true] {
            assert_eq!(extrude(outline, caps), Err(Refused::MeetsItself));
        }
    }
    // A thousandth of a millimetre above the side the corner touches nothing.
    assert_eq!(extrude(&on_a_side(0.001), false), Ok(12));
}

#[test]
fn a_profile_with_too_many_sides_close_together_is_refused_and_not_searched() {
    let around = |corners: &[Vec3]| {
        let closed: Vec<Vec3> = corners.iter().chain(corners.first()).copied().collect();
        let paths = [closed];
        extruded(&forward(&paths), None, &settings(256, 30.0, false)).map(|cage| cage.around)
    };
    // A zigzag between the corners (-k h, k h) and (1, 1) + (k + 1/2) h (-1, 1), with
    // h = 0.00005: sides 1.4 mm long and 0.00007 mm apart, whose boxes all meet one another.
    // It returns through (-5, -5), clear of them and nearly in line with its last and its
    // first side, so each side of the zigzag adds a corner.
    let zigzag = |teeth: usize| {
        let at = |tooth: f64| p(-tooth * 5e-5, tooth * 5e-5);
        let mut corners = Vec::new();
        for tooth in 0..teeth {
            corners.push(at(tooth as f64));
            corners.push(p(1.0, 1.0) + at(tooth as f64 + 0.5));
        }
        corners.extend([at(teeth as f64), p(-5.0, -5.0)]);
        around(&corners)
    };
    // 50 teeth are 100 sides and 100 corners.
    assert_eq!(zigzag(50), Ok(256));
    // 2200 teeth are 4400 sides, 4400 * 4399 / 2 = 9677800 pairs of them: all but the
    // neighbours are measured, none meets, and 4400 corners are more than 256 segments.
    assert_eq!(zigzag(2200), Err(Refused::Corners(4400)));
    // 2300 teeth are 4600 * 4599 / 2 - 4599 = 10573101 pairs that are not neighbours, above
    // the 10 million that are measured.
    assert_eq!(zigzag(2300), Err(Refused::Tangled));
    // A comb of 8000 sides between x = 0 and x = 1, each 0.001 mm above the last: 32 million
    // pairs lie beside one another along x, but no box meets another but its neighbours', so
    // none is measured. It returns from (0, 8) through (40, 9) and (40, -1), above and below
    // the comb, and each of its 8003 points is a corner. The same comb with x and y exchanged
    // lies the other way to whichever direction the sides are swept along.
    let mut comb: Vec<Vec3> = (0..=8000)
        .map(|step| p(f64::from(step % 2), f64::from(step) * 1e-3))
        .collect();
    comb.extend([p(40.0, 9.0), p(40.0, -1.0)]);
    assert_eq!(around(&comb), Err(Refused::Corners(8003)));
    let turned: Vec<Vec3> = comb.iter().map(|corner| p(corner.y, corner.x)).collect();
    assert_eq!(around(&turned), Err(Refused::Corners(8003)));
}

#[test]
fn the_sides_passed_beside_one_another_are_counted_on_from_one_chain_to_the_next() {
    // About +Z the sides are swept along Y. A comb of 100 sides between y = 0 and y = 1, each
    // 0.001 mm further along x than the last, returns through (1, 40) and (-1, 40). Its 100
    // sides and the two that leave and reach it all start at y = 0 and lie beside one another
    // along Y: 102 * 101 / 2 = 5151 pairs. The side at y = 40 lies beside those two: 5153.
    // No box meets another but its neighbours', so no distance is measured.
    let mut comb: Vec<Vec3> = (0..=100)
        .map(|step| p(f64::from(step) * 1e-3, f64::from(step % 2)))
        .collect();
    comb.extend([p(1.0, 40.0), p(-1.0, 40.0)]);
    let searched = |passed: usize| {
        let mut search = Search {
            passed,
            measured: 0,
        };
        let meets = meets_itself(&comb, true, Vec3::Z, 0.0, &mut search);
        (meets, search.passed, search.measured)
    };
    assert_eq!(searched(0), (Ok(false), 5153, 0));
    // One chain of the most source points has 32768 * 32767 / 2 pairs of sides, and as many
    // are passed: chains that share a search, as the sections of a loft do, are refused past
    // that.
    assert_eq!(PASSING_BUDGET, 536_854_528);
    assert_eq!(searched(536_854_528 - 5153), (Ok(false), 536_854_528, 0));
    assert_eq!(searched(536_854_528 - 5152).0, Err(Refused::Tangled));
}

#[test]
fn an_arc_turning_by_a_negative_angle_leaves_and_arrives_the_way_it_runs() {
    use crate::path::PathSpan;
    // A line from (0, 0) to (10, 0), then the half circle of radius 5 about (10, -5) down to
    // (10, -10), clockwise seen from +Z: a turn of -pi about +Z, or of +pi about -Z. Either way
    // it leaves (10, 0) heading right, as the line arrives there, and arrives heading left.
    let line = PathSpan::Line {
        a: p(0.0, 0.0),
        b: p(10.0, 0.0),
    };
    let half = |axis: Vec3, angle: f64| PathSpan::Arc {
        a: p(10.0, 0.0),
        center: p(10.0, -5.0),
        axis,
        angle,
    };
    let pi = std::f64::consts::PI;
    let (right, left) = (p(1.0, 0.0), p(-1.0, 0.0));
    // The outline is closed through (0, -10): its corners are there and at (0, 0), of 90
    // degrees each. From (0, 0) round to (0, -10) it is 10 + 5 pi + 10 = 35.7 mm, and back
    // 10 mm: of sixteen segments 12 of 2.98 mm and 4 of 2.5 mm, so the columns of the first
    // ring that stay sharp are its controls 0 and 12, over two layers.
    let back = [p(10.0, -10.0), p(0.0, -10.0), p(0.0, 0.0)];
    for (axis, angle) in [(Vec3::Z, -pi), (-Vec3::Z, pi)] {
        let curve = Sampled::along(&[line, half(axis, angle)], 0.001, MAX_SOURCE_POINTS).unwrap();
        // It is the right-hand half of the circle, down to (10, -10).
        for sample in &curve.points[1..] {
            assert!(sample.x > 10.0 - 1e-9 && (sample.dist(p(10.0, -5.0)) - 5.0).abs() < 1e-9);
        }
        assert!(near(curve.points[curve.points.len() - 1], p(10.0, -10.0)));
        let [leaves, arrives] = curve.pieces[1].tangents;
        assert!(
            near(leaves, right) && near(arrives, left),
            "{leaves:?} {arrives:?}"
        );
        let paths = [
            Path {
                points: &curve.points,
                pieces: &curve.pieces,
                tolerance: curve.tolerance,
                forward: true,
            },
            Path {
                points: &back,
                pieces: &[],
                tolerance: 0.0,
                forward: true,
            },
        ];
        let cage = extruded(&paths, None, &settings(16, 30.0, false)).unwrap();
        assert_eq!(cage.creases, [[0, 16], [12, 28], [16, 32], [28, 44]]);
    }
}

#[test]
fn stations_that_lie_in_one_line_make_no_ring_and_are_refused() {
    let open = |outline: &[(f64, f64)], segments: usize| {
        let paths = sides(&outline.iter().map(|&(x, y)| p(x, y)).collect::<Vec<_>>());
        extruded(&forward(&paths), None, &settings(segments, 180.0, false))
            .map(|cage| cage.points[..cage.around].to_vec())
    };
    // A W under the x axis, closed over (2, 1): six sides of sqrt 5 each. Read without corners,
    // three stations a third of the outline apart are (0, 0), (2, 0) and (4, 0), in one line.
    // The controls of a ring of three add up to its stations, so each is twice its station
    // less a third of that sum: (-2, 0), (2, 0) and (6, 0), whose side quads lie in one plane.
    let w = [
        (0.0, 0.0),
        (1.0, -2.0),
        (2.0, 0.0),
        (3.0, -2.0),
        (4.0, 0.0),
        (2.0, 1.0),
    ];
    assert_eq!(open(&w, 3), Err(Refused::Collapsed));
    // With (2, 0) a billionth of a millimetre higher the stations lie that close to one line,
    // and their controls enclose 8e-9 mm2 inside 16 mm of ring: still none.
    let mut nearly = w;
    nearly[2].1 = 1e-9;
    assert_eq!(open(&nearly, 3), Err(Refused::Collapsed));
    // Four stations of it, 1.5 sides apart, are (0, 0), (1.5, -1), (3, -2) and (3, 0.5): a
    // ring round an area.
    assert_eq!(open(&w, 4).map(|ring| ring.len()), Ok(4));
    // Three stations that are not in one line, the corners of a triangle with sides of 2, are
    // a ring: its controls are twice each corner less their centre (1, sqrt 3 / 3).
    let height = 3.0_f64.sqrt();
    let ring = open(&[(0.0, 0.0), (2.0, 0.0), (1.0, height)], 3).unwrap();
    let expected = [
        p(-1.0, -height / 3.0),
        p(3.0, -height / 3.0),
        p(1.0, 5.0 * height / 3.0),
    ];
    for (control, expected) in ring.iter().zip(expected) {
        assert!(near(*control, expected), "{control:?} {expected:?}");
    }
}

#[test]
fn a_source_curve_is_measured_for_its_reach_its_length_and_the_ends_it_shares() {
    // 60000 and 80000 mm along two axes are 100000 mm from the origin, which is in reach; a
    // millimetre along the third is beyond it, and so is what is no point.
    assert!(!out_of_reach([p(0.0, 0.0), p(60_000.0, 80_000.0)]));
    assert!(!out_of_reach([]));
    assert!(out_of_reach([
        p(0.0, 0.0),
        Vec3::new(60_000.0, 80_000.0, 1.0)
    ]));
    assert!(out_of_reach([p(100_000.1, 0.0)]));
    assert!(out_of_reach([p(f64::NAN, 0.0)]) && out_of_reach([p(0.0, f64::INFINITY)]));
    // Two chords of 4e-8 mm are shorter than two curves that join may be apart, 1e-7 mm. Two
    // of 6e-8 mm are not, though their ends are 8.5e-8 mm apart.
    let curve = |points: &[Vec3]| Sampled {
        points: points.to_vec(),
        ..Sampled::default()
    };
    assert!(curve(&[p(0.0, 0.0), p(4e-8, 0.0), p(4e-8, 4e-8)]).is_short());
    assert!(!curve(&[p(0.0, 0.0), p(6e-8, 0.0), p(6e-8, 6e-8)]).is_short());
    assert!(Sampled::default().is_short() && !curve(&[p(0.0, 0.0), p(1.0, 0.0)]).is_short());
    // The four sides of a rectangle meet two by two, and so do the two ends of one closed
    // curve. A fifth curve from a corner is a third end there, and a sixth that stops 5e-8 mm
    // from that corner a fourth; one that stops 2e-7 mm from it is not.
    let sides: Vec<Sampled> = rectangle().iter().map(|side| curve(side)).collect();
    assert_eq!(ends_meeting(&sides), 2);
    assert_eq!(
        ends_meeting(&[curve(&[p(0.0, 0.0), p(1.0, 0.0), p(0.0, 0.0)])]),
        2
    );
    assert_eq!(ends_meeting(&[] as &[Sampled]), 0);
    assert_eq!(ends_meeting(&[curve(&[p(0.0, 0.0), p(1.0, 0.0)])]), 1);
    let mut branching = sides.clone();
    branching.push(curve(&[p(40.0, 30.0), p(50.0, 40.0)]));
    assert_eq!(ends_meeting(&branching), 3);
    branching.push(curve(&[p(60.0, 30.0), p(40.0 + 5e-8, 30.0)]));
    assert_eq!(ends_meeting(&branching), 4);
    branching.push(curve(&[p(60.0, 50.0), p(40.0, 30.0 + 2e-7)]));
    assert_eq!(ends_meeting(&branching), 4);
}
