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
fn sides(corners: &[Vec3]) -> Vec<Vec<Vec3>> {
    Ring::new(corners.to_vec())
        .edges()
        .map(|(a, b)| vec![*a, *b])
        .collect()
}

fn forward(paths: &[Vec<Vec3>]) -> Vec<(&[Vec3], bool)> {
    paths.iter().map(|path| (path.as_slice(), true)).collect()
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
fn volume(cage: &Extruded) -> f64 {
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
fn open_edges(cage: &Extruded) -> usize {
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
    let cage = extruded(&[(&circle, true)], None, &settings(16, 30.0, true)).unwrap();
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
    let cage = extruded(&[(&coarse, true)], None, &settings(16, 30.0, true)).unwrap();
    assert_eq!(cage.points.len(), 3 * 16 + 2 * 9);
    assert_eq!(open_edges(&cage), 0);
}

#[test]
fn the_faces_point_outward_whichever_way_the_profile_runs_and_goes() {
    let mut paths = rectangle();
    paths.reverse();
    let backward: Vec<(&[Vec3], bool)> = paths.iter().map(|path| (&path[..], false)).collect();
    let z_range = |cage: &Extruded| {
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
fn convex_quads(cage: &Extruded) -> bool {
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
fn grid_corners(cage: &Extruded, layers: usize) -> Vec<Vec3> {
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
