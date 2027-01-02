//! #15418 (PR #16594): the boolean's cleanup merges faces on different surfaces only where no
//! tolerance has to grow. Two planes cover each other within upstream's plane tolerance (the
//! gain 10 over 10000: `5e-4` of the smaller face tolerance, 5e-9 for faces of tolerance 1e-5),
//! well below the tenth of it under which upstream raises nothing, so near-coplanar faces from
//! a boolean's rounding still merge as upstream merges them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::boolean::api_brep::boolean_union;
use solidcore::boolean::operand_tolerances::matched_tolerances;
use solidcore::mass::integrator::properties::brep_volume_default;
use solidcore::primitive::api_primitives::create_box;
use solidcore::query::api_queries::get_faces;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::{Kernel, Point3};

/// A 10 cube at the origin united with a 10 x 10 x 10 box at x = 5 moved `dy` off along y: the
/// two front faces lie on the planes y = 0 and y = `dy`, crossing at the edge x = 10.
fn union_offset(dy: f64) -> (Kernel, solidcore::Brep) {
    let mut k = Kernel::default();
    let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let b = create_box(&mut k, Point3::new(5.0, dy, 0.0), 10.0, 10.0, 10.0).unwrap();
    let u = boolean_union(&mut k, a, b).unwrap();
    (k, u)
}

/// Fronts `dy` apart below the plane cover tolerance (5e-9) merge: the union is the 15 x 10 x
/// 10 box's 6 faces, valid at Level 2. These include the flanged enclosure's (1.2e-10 to
/// 9.8e-10 apart, #16594's gate), which a cover within a tenth of the face tolerance divided
/// by 10000 (1e-10) left as two faces each.
#[test]
fn near_coplanar_fronts_merge_below_the_plane_cover_tolerance() {
    for dy in [0.0, 2e-10, 1e-9, 4.5e-9] {
        let (mut k, mut u) = union_offset(dy);
        let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "dy {dy}: {lines:?}");
        assert_eq!(get_faces(&u).unwrap().len(), 6, "dy {dy}");
    }
}

/// Fronts `dy` apart above the plane cover tolerance stay two faces, as upstream keeps them;
/// the body is valid at Level 2.
#[test]
fn near_coplanar_fronts_stay_apart_above_the_plane_cover_tolerance() {
    for dy in [5.5e-9, 1e-8] {
        let (mut k, mut u) = union_offset(dy);
        let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "dy {dy}: {lines:?}");
        assert!(get_faces(&u).unwrap().len() > 6, "dy {dy}");
    }
}

/// One operand of [`interleaved_grids_union`]: the strips of an `n` x `n` grid whose index
/// has parity `parity`, `w` wide and `2 w` apart, on z = 0: those along x 1 high, those along
/// y 2 high, united one after another into one grid whose bottom is one face.
fn grid(k: &mut Kernel, n: u32, w: f64, parity: u32) -> solidcore::Brep {
    let length = 2.0 * w * f64::from(n);
    let mut all: Option<solidcore::Brep> = None;
    for i in (0..n).filter(|i| i % 2 == parity) {
        let at = 2.0 * w * f64::from(i);
        for strip in [
            create_box(k, Point3::new(0.0, at, 0.0), length, w, 1.0).unwrap(),
            create_box(k, Point3::new(at, 0.0, 0.0), w, length, 2.0).unwrap(),
        ] {
            all = Some(match all {
                Some(a) => boolean_union(k, a, strip).unwrap(),
                None => strip,
            });
        }
    }
    all.unwrap()
}

/// The even strips of an `n` x `n` woven grid united with the odd ones, as a woven panel's
/// halves are joined: the two bottoms lie on one plane and coincide on the squares where a
/// strip of one grid crosses a strip of the other. Checks the union's exact volume (a closed
/// form) and that it is valid at Level 2, and returns the points its imprint classified on
/// the faces it split ([`solidcore::kernel::WorkCounters::split_face_classifications`]) and
/// its faces, edges and vertices.
fn interleaved_grids_union(n: u32) -> (u64, [usize; 3]) {
    let mut k = Kernel::default();
    let w = 1.0;
    let a = grid(&mut k, n, w, 0);
    let b = grid(&mut k, n, w, 1);
    k.work_counters.reset();
    let mut u = boolean_union(&mut k, a, b).unwrap();
    let classified = k.work_counters.split_face_classifications();
    let length = 2.0 * w * f64::from(n);
    let exact = f64::from(n) * length * w * (1.0 + 2.0) - f64::from(n * n) * w * w;
    let volume = brep_volume_default(&k, &mut u, 1e-9).unwrap();
    let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{n} x {n}: {lines:?}");
    let topology = [
        get_faces(&u).unwrap().len(),
        solidcore::topology::brep::p1::edges(&u, None)
            .unwrap()
            .len(),
        solidcore::topology::brep::p1::vertices(&u, None)
            .unwrap()
            .len(),
    ];
    println!("{n} x {n} interleaved grids: {classified} points classified on split faces, volume {volume}, faces, edges, vertices {topology:?}");
    assert!(
        (volume - exact).abs() <= 1e-9 * exact,
        "volume {volume}, exact {exact}"
    );
    (classified, topology)
}

/// Joining two woven grids whose bottoms are each one face imprints every crossing of a
/// strip of one with a strip of the other in both bottoms; each imprint splits a bottom
/// face and classifies what is still to be imprinted there on its two parts: 61 and 286
/// points for 4 x 4 and 8 x 8 strips, about four times for four times the crossings. (288
/// before an edge definition lying along the edge that splits a bottom followed its imprinted
/// end vertices to the new part, tangency-labs/solidcore#3700: the 8 x 8 join then classifies
/// two points fewer on its later splits, with the same faces, edges and vertices.)
/// Upstream's `UpdateFaces` also classified every coincident proto edge of every proto face
/// on the split face, all of them on the one bottom: 226 and 8265 points, 37 times for four
/// times the crossings. A woven panel of 144 strips spent most of its joins' time there.
#[test]
fn interleaved_grids_on_one_plane_classify_no_coincident_edges_at_face_splits() {
    let counts = [4, 8].map(interleaved_grids_union);
    assert_eq!(counts.map(|c| c.0), [61, 286]);
    assert_eq!(counts.map(|c| c.1), [[66, 219, 146], [226, 819, 546]]);
}

/// A strip `w` wide across the `n` x `n` grid of [`grid`] on its diagonal, standing on z = 0:
/// its sides are planes, its top a cubic B-spline that waves between 1.4 and 2.6 high, so it
/// runs over the grid's strips of height 1 and dips into those of height 2.
fn wavy_diagonal_strip(k: &mut Kernel, n: u32, w: f64) -> solidcore::Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::Vec3;
    use solidcore::primitive::api_curves::{create_curve, create_line_segment};
    use solidcore::sweep::api_brep::create_linear_sweep;
    use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};
    let length = 2.0 * w * f64::from(n) * SQRT_2;
    let at =
        |s: f64, z: f64| Point3::new(FRAC_1_SQRT_2 * s + 0.5 * w, FRAC_1_SQRT_2 * s - 0.5 * w, z);
    let waves = 4 * n;
    let top: Vec<Point3> = (0..=waves)
        .map(|i| {
            let s = length * (1.0 - f64::from(i) / f64::from(waves));
            at(s, if i % 2 == 0 { 1.4 } else { 2.6 })
        })
        .collect();
    let line = |a: Point3, b: Point3| Curve::from(create_line_segment(a, b).unwrap());
    let curves = [
        line(at(0.0, 0.0), at(length, 0.0)),
        line(at(length, 0.0), at(length, 1.4)),
        Curve::from(create_curve(&top).unwrap()),
        line(at(0.0, 1.4), at(0.0, 0.0)),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_linear_sweep(
        k,
        &refs,
        Vec3::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0),
        w,
        true,
    )
    .unwrap()
}

/// The union of the woven `n` x `n` grid with [`wavy_diagonal_strip`], checked valid at
/// Level 2: the faces its shell walks marked
/// ([`solidcore::kernel::WorkCounters::shell_traversal_faces`]), its faces, edges and
/// vertices, and its volume.
fn grid_and_strip_shell_walks(n: u32) -> (u64, [usize; 3], f64) {
    let mut k = Kernel::default();
    let w = 1.0;
    let (a, b) = (grid(&mut k, n, w, 0), grid(&mut k, n, w, 1));
    let woven = boolean_union(&mut k, a, b).unwrap();
    let strip = wavy_diagonal_strip(&mut k, n, w);
    k.work_counters.reset();
    let mut u = boolean_union(&mut k, woven, strip).unwrap();
    let marked = k.work_counters.shell_traversal_faces();
    let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{n} x {n}: {lines:?}");
    let topology = [
        get_faces(&u).unwrap().len(),
        solidcore::topology::brep::p1::edges(&u, None)
            .unwrap()
            .len(),
        solidcore::topology::brep::p1::vertices(&u, None)
            .unwrap()
            .len(),
    ];
    let volume = brep_volume_default(&k, &mut u, 1e-9).unwrap();
    println!("{n} x {n} grid and a diagonal strip: {marked} faces marked by shell walks, faces, edges, vertices {topology:?}, volume {volume:?}");
    (marked, topology, volume)
}

/// The union deletes the faces of the grid inside the strip and of the strip inside the
/// grid in one batch per operand, then reconciles each surviving shell once: 104 and 292
/// faces marked for 4 x 4 and 8 x 8 strips (essentially once per surviving face).
/// Per-face breadth-first early-exit walks marked 862 and 3194 faces, and upstream's
/// depth-first walks marked 4936 and 27464 faces. The union is the one the depth-first
/// walks make: valid, 91 faces, 289 edges, 191 vertices and 90.2478725649763 of volume
/// for 4 x 4, 271, 945, 627 and 339.57198870404693 for 8 x 8.
#[test]
fn deleting_faces_inside_a_union_walks_only_near_the_face() {
    let unions = [4, 8].map(grid_and_strip_shell_walks);
    assert_eq!(unions.map(|u| u.0), [104, 292]);
    assert_eq!(unions.map(|u| u.1), [[91, 289, 191], [271, 945, 627]]);
    for (u, reference) in unions.iter().zip([90.2478725649763, 339.57198870404693]) {
        assert!(
            (u.2 - reference).abs() <= 1e-12 * reference,
            "volume {}, depth first {reference}",
            u.2
        );
    }
}

/// A shelf shifted left by `d` inside a pocket overhangs the left inner wall by `d` and stops
/// `d` short of the right inner wall. Across the entire tolerance boundary `[0, 2.5e-5]`
/// (`[5e-6, 2e-5)` previously failed with `NoRadialEdgeUse` because `split_edges_at_vertices`
/// / `coincident_line_edges` mated edges at `2e-5` while planar `surface_coincidence_check`
/// tested at `5e-6`), the union must produce a valid closed manifold solid with the exact
/// analytic volume.
#[test]
fn shifted_shelf_join_succeeds_across_coincidence_tolerance_window() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use solidcore::topology::brep::p2::is_manifold_solid;

    for d in [
        0.0,
        4.9e-6,
        5.0e-6,
        7.0e-6,
        1.0e-5,
        1.3169768e-5,
        1.9e-5,
        2.01e-5,
    ] {
        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let pocket = create_box(&mut k, Point3::new(2.0, 2.0, 2.0), 16.0, 16.0, 18.0).unwrap();
        let body = boolean_difference(&mut k, outer, pocket).unwrap();
        let shelf = create_box(&mut k, Point3::new(2.0 - d, 8.0, 2.0), 16.0, 2.0, 18.0).unwrap();
        let mut joined = boolean_union(&mut k, body, shelf)
            .unwrap_or_else(|e| panic!("d={d:e}: union failed: {e}"));
        assert!(
            is_manifold_solid(&joined).unwrap(),
            "d={d:e}: not manifold solid"
        );
        let lines = check_brep(&mut k, &mut joined, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "d={d:e}: check failed: {lines:?}");

        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let vol = brep_volume(&k, &mut joined, 1e-10, &attrs).unwrap();
        let gap_open = d >= 2e-5;
        let expected = 3968.0 - if gap_open { 36.0 * d } else { 0.0 };
        // Tolerance 1e-5 is >70x smaller than the gap volume 36*d = 7.236e-4 at d = 2.01e-5.
        assert!(
            (vol - expected).abs() < 1e-5,
            "d={d:e}: volume {vol} vs expected {expected}"
        );
        // Gap closed: two rectangular pockets (16 faces, 36 edges, 24 vertices).
        // Gap open: one C-shaped pocket around the shelf (15 faces, 36 edges, 24 vertices).
        let expected_counts = if gap_open { [15, 36, 24] } else { [16, 36, 24] };
        assert_eq!(
            [
                joined.face_list().len(),
                joined.edge_list().len(),
                joined.vertex_list().len(),
            ],
            expected_counts,
            "d={d:e}: unexpected topology counts"
        );
        // Every vertex lies on the exact boundary S of (outer \ pocket) U shelf within the
        // coincidence snap distance (<= d when snapped, <= 1e-9 when the gap stays open).
        let max_v_dist = if gap_open { 1e-9 } else { d + 1e-9 };
        let x_planes = [0.0, 2.0, 18.0 - d, 18.0, 20.0];
        let y_planes = [0.0, 2.0, 8.0, 10.0, 18.0, 20.0];
        let z_planes = [0.0, 2.0, 20.0];
        for &vid in joined.vertex_list() {
            let p = solidcore::topology::vertex::point(&joined, vid).unwrap();
            let dx = x_planes
                .iter()
                .map(|&x| (p.x - x).abs())
                .fold(f64::INFINITY, f64::min);
            let dy = y_planes
                .iter()
                .map(|&y| (p.y - y).abs())
                .fold(f64::INFINITY, f64::min);
            let dz = z_planes
                .iter()
                .map(|&z| (p.z - z).abs())
                .fold(f64::INFINITY, f64::min);
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            assert!(
                dist <= max_v_dist,
                "d={d:e}: vertex {p:?} is {dist:e} off operand planes (max {max_v_dist:e})"
            );
        }
    }
}

/// A `2 n` x `2 n` x 1 plate less one tool of `n` x `n` separate cylinders of radius 0.5, 2
/// apart, whose ends lie on the plate's faces, and with `ball` a ball of radius 0.7 between
/// four of them, centred halfway up the plate: checked valid at Level 2 and of the exact
/// volume. The definitions the imprint looked at after the splits of the plate's two faces
/// ([`solidcore::kernel::WorkCounters::split_face_definitions`]), and the pairs of faces the
/// check for hairline strips compared
/// ([`solidcore::kernel::WorkCounters::strip_face_pairs`]).
fn holed_plate_work(n: u32, ball: bool) -> (u64, u64) {
    use solidcore::boolean::api_brep::{boolean_difference, combine_disjoint_breps};
    use solidcore::primitive::api_primitives::{create_cylinder, create_sphere};

    let mut k = Kernel::default();
    let side = 2.0 * f64::from(n);
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), side, side, 1.0).unwrap();
    let mut pins = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let at = Point3::new(1.0 + 2.0 * f64::from(i), 1.0 + 2.0 * f64::from(j), 0.0);
            pins.push(create_cylinder(&mut k, at, 0.5, 1.0).unwrap());
        }
    }
    if ball {
        pins.push(create_sphere(&mut k, Point3::new(2.0, 2.0, 0.5), 0.7).unwrap());
    }
    let tool = combine_disjoint_breps(&mut k, pins).unwrap();
    k.work_counters.reset();
    let mut cut = boolean_difference(&mut k, plate, tool).unwrap();
    let looked_at = k.work_counters.split_face_definitions();
    let compared = k.work_counters.strip_face_pairs();
    let lines = check_brep(&mut k, &mut cut, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{n} x {n}: {lines:?}");
    let faces = 6 + (n * n) as usize + usize::from(ball);
    assert_eq!(get_faces(&cut).unwrap().len(), faces);
    let volume = brep_volume_default(&k, &mut cut, 1e-9).unwrap();
    let mut exact = side * side - f64::from(n * n) * std::f64::consts::FRAC_PI_4;
    if ball {
        // the ball between two planes 0.5 either side of its centre
        exact -= std::f64::consts::PI * (0.7 * 0.7 - 1.0 / 12.0);
    }
    assert!(
        (volume - exact).abs() <= 1e-9 * exact,
        "{n} x {n}: volume {volume}, exact {exact}"
    );
    println!(
        "{n} x {n} holes: {looked_at} definitions looked at after face splits, {compared} \
         pairs of faces compared for strips"
    );
    (looked_at, compared)
}

/// tangency-labs/solidcraft#35333: each rim of a hole splits a face of the plate, and no
/// split can move another hole's definitions, so a split looks at its own hole's vertex
/// definition and at no other. With N holes there are 2 N splits; every split looked at all
/// 2 N definitions but the edge it imprints, 2 N (2 N - 1) in all.
#[test]
fn a_rim_looks_only_at_the_definitions_its_split_can_move() {
    let looked_at = [4, 8].map(|n| holed_plate_work(n, false).0);
    assert_eq!(looked_at, [2 * 16, 2 * 64]);
}

/// tangency-labs/solidcraft#35333: no face of a square plate can be a hairline strip of a wall
/// of a pin that stands square on it, nor the other way round, which the kinds and directions of
/// the surfaces tell. Each face that was classified compared itself with every face of the other
/// body, so the pairs grew with the square of the holes.
#[test]
fn pins_square_to_a_plate_are_not_compared_with_it_for_strips() {
    let compared = [4, 8].map(|n| holed_plate_work(n, false).1);
    assert_eq!(compared, [0, 0]);
    // the control: with a ball among the pins, which no kind or direction rules out against
    // the plate, each piece the rims cut from the plate's two faces is compared with the ball
    for n in [4, 8] {
        let (_, compared) = holed_plate_work(n, true);
        let pieces = u64::from(2 * n * n);
        assert!(compared >= pieces, "{n} x {n}: {compared} pairs compared");
    }
}

/// The prism over z from `low` to `high` of a star of `n` corners about the z axis, 20 out and 18
/// in by turns, turned by `turn` of a corner's step.
fn star(k: &mut Kernel, n: u32, turn: f64, low: f64, high: f64) -> solidcore::Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::det;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;

    let corner = |i: u32| {
        let r = if i % 2 == 0 { 20.0 } else { 18.0 };
        let t = 2.0 * std::f64::consts::PI * (f64::from(i % n) + turn) / f64::from(n);
        Point3::new(r * det::cos(t), r * det::sin(t), low)
    };
    let sides: Vec<Curve> = (0..n)
        .map(|i| Curve::from(create_line_segment(corner(i), corner(i + 1)).unwrap()))
        .collect();
    let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    create_linear_sweep(k, &sides, Point3::new(0.0, 0.0, 1.0), high - low, true).unwrap()
}

/// A star of `n` corners raised by another on its face: the pairs of flat faces whose distance
/// was measured ([`solidcore::kernel::WorkCounters::flat_face_pairs`]) and those compared for
/// hairline strips ([`solidcore::kernel::WorkCounters::strip_face_pairs`]). With `turned` the
/// upper one is turned by half a tooth, so no wall runs on into another and every tooth of the
/// one crosses two of the other's.
fn stacked_stars_work(n: u32, turned: bool) -> (u64, u64) {
    let mut k = Kernel::default();
    let mut lower = star(&mut k, n, 0.0, 0.0, 5.0);
    let mut upper = star(&mut k, n, if turned { 1.0 } else { 0.0 }, 5.0, 8.0);
    k.work_counters.reset();
    // as every boolean of the app prepares its operands: this is what measures the planes
    matched_tolerances(&mut k, &mut lower, &mut upper).unwrap();
    let mut whole = boolean_union(&mut k, lower, upper).unwrap();
    let measured = k.work_counters.flat_face_pairs();
    let compared = k.work_counters.strip_face_pairs();
    let lines = check_brep(&mut k, &mut whole, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{n} {turned}: {lines:?}");
    // the walls of one run on into the other's; or they cross once in each of the `n` steps, and
    // between two crossings one of the two stands out past the other, in a flat face
    let faces = if turned { 3 * n + 2 } else { n + 2 };
    assert_eq!(
        get_faces(&whole).unwrap().len(),
        faces as usize,
        "{n} {turned}"
    );
    let volume = brep_volume_default(&k, &mut whole, 1e-9).unwrap();
    // `n` triangles between two corners and the axis
    let step = 2.0 * std::f64::consts::PI / f64::from(n);
    let exact = f64::from(n) * 0.5 * 20.0 * 18.0 * solidcore::math::det::sin(step) * 8.0;
    assert!(
        (volume - exact).abs() <= 1e-9 * exact,
        "{n} {turned}: volume {volume}, exact {exact}"
    );
    println!(
        "{n} corners, turned {turned}: {measured} distances measured, {compared} pairs compared"
    );
    (measured, compared)
}

/// tangency-labs/solidcraft#18061: of the planes of two bodies nearly all meet among the
/// vertices, or stand no closer than two seen before; those are told apart without their distance
/// being measured, and no face with a corner off a plane is a hairline strip beside it. Extruding
/// a face of a converted mesh measured every pair of both bodies' faces, the square of its edges.
#[test]
fn a_prism_on_a_face_of_many_edges_measures_a_few_planes_for_each_of_its_walls() {
    for turned in [false, true] {
        for n in [64, 128, 256] {
            let (measured, compared) = stacked_stars_work(n, turned);
            let most = 4 * u64::from(n);
            assert!(
                (1..=most).contains(&measured),
                "{n} {turned}: {measured} distances measured"
            );
            assert!(compared <= most, "{n} {turned}: {compared} pairs compared");
        }
    }
}
