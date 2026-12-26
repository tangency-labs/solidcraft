//! The fork's perforated plate (tangency-labs/smlib@edf7414, capi test `ops_kernel`; the
//! case of WR-527, #1526/#1527, #2363), ported: k x k r 2 holes on a 20 mm pitch, k = 8
//! and 16, united in balanced rounds with `boolean_2d` and cut from the plate in 2D.
//! Upstream's work there grows with the square of the holes: `Boolean2D` grows every
//! face's plane to cover the whole sheet, so every pair of faces passed the coincident
//! surface check and classified its edges on the other face, and each hole imprinted in
//! the plate classified every hole imprinted before it.
//!
//! The fork's test checked a ratio of times (`t256 <= 8 t64 + 0.1`), which tripped under
//! load. It now counts the work (`SmWorkCounters`, here [`Kernel::work_counters`]) and
//! prints the time without checking it. With WR-527's box tests the holes' boxes
//! lie apart, so the unions pair no faces, and the cut pairs the plate's one face with each
//! hole: k^2 face pairs, 64 and 256, four times the pairs for four times the holes. Each
//! hole imprinted in the plate lies outside the other holes' boxes, so no inner loop is
//! classified: 0 and 0. Without that box test (the fork before edf7414, and this port
//! before it became the only path) the same run classified 4032 = 64 x 63 and
//! 65280 = 256 x 255 loops, the n^2 the count is there to catch. Upstream also pairs every face, 2080 = 64 x 65 / 2 and
//! 32896 = 256 x 257 / 2 pairs, which this test refuses. The plate
//! keeps its exact area either way.
//!
//! Not the fork's: the same plate as a solid, 12 thick, with its holes cut in 3D by one
//! `boolean_lists` call (`plate_cut_marks_one_face_for_each_face_it_deletes`,
//! `plate_cut_solves_no_proto_vertex_that_has_proto_edges`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use std::f64::consts::PI;
use std::time::Instant;

use solidcore::boolean::api_brep::{
    boolean as boolean_3d, boolean_2d, boolean_lists, boolean_union, Boolean2d, Boolean2dOutcome,
};
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_area, brep_volume_default};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::primitive::api_trim_ops::create_planar_faces;
use solidcore::topology::brep::p1;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::{Brep, Kernel};

const RADIUS: f64 = 2.0;
const PITCH: f64 = 20.0;

fn boolean(k: &mut Kernel, a: Brep, b: Brep, op: Boolean2d) -> Brep {
    match boolean_2d(k, a, b, op).unwrap() {
        Boolean2dOutcome::Result(r) => r,
        Boolean2dOutcome::Unassigned { .. } => panic!("2D boolean left its operands"),
    }
}

/// A planar face bounded by the circle r 2 about (x, y, 0) (`smlib_planar_faces` of one
/// full arc: `SmApiCreatePlanarFaces` of an `SmCircle`).
fn disk(k: &mut Kernel, x: f64, y: f64) -> Brep {
    let frame = Axis2Placement::new(Point3::new(x, y, 0.0), Vec3::X, Vec3::Y);
    let circle = Ellipse::create_canonical_circle(k, &frame, RADIUS, None, None).unwrap();
    create_planar_faces(k, &[Curve::from(circle)]).unwrap()
}

/// The `w` x `w` plate from the origin (`smlib_planar_faces` of its four sides).
fn plate(k: &mut Kernel, w: f64) -> Brep {
    let corners = [(0.0, 0.0), (w, 0.0), (w, w), (0.0, w), (0.0, 0.0)];
    let sides: Vec<Curve> = corners
        .windows(2)
        .map(|s| {
            let (start, end) = (s[0], s[1]);
            Curve::from(
                create_line_segment(
                    Point3::new(start.0, start.1, 0.0),
                    Point3::new(end.0, end.1, 0.0),
                )
                .unwrap(),
            )
        })
        .collect();
    create_planar_faces(k, &sides).unwrap()
}

/// The plate with `n` x `n` holes cut in 2D: checks its exact area, its face pairs (n^2)
/// and its inner loops classified (none), and returns the face pairs.
fn plate_pairs(n: u32) -> u64 {
    let mut k = Kernel::default();
    let t0 = Instant::now();
    k.work_counters.reset();
    let mut holes = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (PITCH * f64::from(i + 1), PITCH * f64::from(j + 1));
            holes.push(disk(&mut k, x, y));
        }
    }
    // united in balanced rounds
    while holes.len() > 1 {
        let mut next = Vec::new();
        let mut round = holes.into_iter();
        while let Some(a) = round.next() {
            match round.next() {
                Some(b) => next.push(boolean(&mut k, a, b, Boolean2d::Union)),
                None => next.push(a),
            }
        }
        holes = next;
    }
    let w = PITCH * f64::from(n + 1);
    let plate = plate(&mut k, w);
    let holes = holes.pop().unwrap();
    assert_eq!(holes.face_list().len(), (n * n) as usize);
    let mut cut = boolean(&mut k, plate, holes, Boolean2d::Difference);
    let seconds = t0.elapsed().as_secs_f64();
    let pairs = k.work_counters.face_pairs();
    let loops = k.work_counters.loops_classified();
    let area = brep_area(&k, &mut cut, 1e-8).unwrap();
    let exact = w * w - f64::from(n * n) * PI * RADIUS * RADIUS;
    println!(
        "plate with {} holes in 2D: {seconds:.3} s, area {area:.6}, exact {exact:.6}",
        n * n
    );
    println!("  {pairs} face pairs examined, {loops} inner loops classified");
    assert!(
        (area - exact).abs() <= 1e-7 * exact.abs(),
        "area {area}, exact {exact}"
    );
    assert_eq!((pairs, loops), (u64::from(n * n), 0));
    pairs
}

#[test]
fn fork_edf7414_perforated_plate_work_grows_as_the_holes() {
    let (pairs64, pairs256) = (plate_pairs(8), plate_pairs(16));
    assert_eq!(pairs256, 4 * pairs64);
}

/// The `w` x `w` plate's sides and its `n` x `n` hole circles r 2 on the pitch, as one
/// list of curves.
fn plate_and_hole_curves(k: &mut Kernel, n: u32) -> (Vec<Curve>, f64) {
    let w = PITCH * f64::from(n + 1);
    let corners = [(0.0, 0.0), (w, 0.0), (w, w), (0.0, w), (0.0, 0.0)];
    let mut curves: Vec<Curve> = corners
        .windows(2)
        .map(|s| {
            let (start, end) = (s[0], s[1]);
            Curve::from(
                create_line_segment(
                    Point3::new(start.0, start.1, 0.0),
                    Point3::new(end.0, end.1, 0.0),
                )
                .unwrap(),
            )
        })
        .collect();
    for i in 0..n {
        for j in 0..n {
            let centre = Point3::new(PITCH * f64::from(i + 1), PITCH * f64::from(j + 1), 0.0);
            let frame = Axis2Placement::new(centre, Vec3::X, Vec3::Y);
            let circle = Ellipse::create_canonical_circle(k, &frame, RADIUS, None, None).unwrap();
            curves.push(Curve::from(circle));
        }
    }
    (curves, w)
}

/// The plate with its `n` x `n` holes made in one call (`create_planar_faces` of its sides
/// and the hole circles, `CreatePlanarFacesWith3DCurves`): checks its one face, its loops
/// and its exact area, and returns the loop walks it took.
///
/// Each hole's loop goes into the face its first point classifies in: the natural face
/// (walking its two loops), then the plate, whose outer loop is walked. The plate holds
/// every hole placed before as an inner loop, and the point lies outside each of them,
/// by more than the walk's tolerance: their walks cannot find it inside or on them, so
/// they are not walked. Three walks a hole, where walking every hole placed before cost
/// `N (N - 1) / 2` more: 2016 for 64 holes, 32640 for 256.
fn plate_in_one_call_walks(n: u32) -> u64 {
    let mut k = Kernel::new(&solidcore::kernel::KernelOptions::default());
    k.memoize_curve_caches = true; // the count is the shortcut's, with the memo on
    let (curves, w) = plate_and_hole_curves(&mut k, n);
    let t0 = Instant::now();
    k.work_counters.reset();
    let mut plate = create_planar_faces(&mut k, &curves).unwrap();
    let seconds = t0.elapsed().as_secs_f64();
    let walks = k.work_counters.loop_walks();
    let holes = u64::from(n * n);
    assert_eq!(plate.face_list().len(), 1);
    assert_eq!(plate.loops().iter().count() as u64, holes + 1);
    let area = brep_area(&k, &mut plate, 1e-8).unwrap();
    let exact = w * w - f64::from(n * n) * PI * RADIUS * RADIUS;
    println!("plate with {holes} holes in one call: {seconds:.3} s, {walks} loop walks");
    assert!(
        (area - exact).abs() <= 1e-7 * exact.abs(),
        "area {area}, exact {exact}"
    );
    walks
}

#[test]
fn a_plate_made_in_one_call_walks_each_hole_a_fixed_number_of_times() {
    assert_eq!(plate_in_one_call_walks(8), 3 * 64);
    assert_eq!(plate_in_one_call_walks(16), 3 * 256);
}

/// The plate's point classifications (`point_3d_classify`, as a hole's loop is placed)
/// are the same, field for field, whether its holes' walks are left out or every loop is
/// walked (`memoize_curve_caches` off): at a grid over the plate and its border, and at
/// points on each hole's circle, inside and outside it by a tenth, one and ten times the
/// classification tolerance, and at its centre. Leaving them out walks fewer loops.
#[test]
fn a_plate_classifies_its_points_the_same_with_its_holes_left_out() {
    use solidcore::intersect::point_class::{PointClassType, PointClassification};
    use solidcore::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
    use solidcore::EntityRef;

    let n = 4;
    let mut k = Kernel::default();
    let (curves, w) = plate_and_hole_curves(&mut k, n);
    let plate = create_planar_faces(&mut k, &curves).unwrap();
    let f = plate.face_list()[0];
    let tol = 1e-6;
    let mut points = Vec::new();
    for i in -2..=42 {
        for j in -2..=42 {
            points.push(Point3::new(
                w * f64::from(i) / 40.0,
                w * f64::from(j) / 40.0,
                0.0,
            ));
        }
    }
    for i in 1..=n {
        for j in 1..=n {
            let (x, y) = (PITCH * f64::from(i), PITCH * f64::from(j));
            points.push(Point3::new(x, y, 0.0));
            for a in 0..12 {
                let (s, c) = det::sin_cos(f64::from(a) * PI / 6.0 + 0.1);
                for d in [0.0, 0.1, -0.1, 1.0, -1.0, 10.0, -10.0] {
                    let r = RADIUS + d * tol;
                    points.push(Point3::new(x + r * c, y + r * s, 0.0));
                }
            }
        }
    }
    let classify = |memo: bool| {
        let mut k = Kernel::new(&solidcore::kernel::KernelOptions::default());
        k.memoize_curve_caches = memo;
        let mut b = plate.clone_standing_for_self().unwrap();
        let classes: Vec<(String, PointClassType)> = points
            .iter()
            .map(|&p| {
                let mut pc = PointClassification::<EntityRef>::new(tol);
                let r = point_3d_classify(
                    &k,
                    &mut b,
                    f,
                    p,
                    tol,
                    false,
                    &mut pc,
                    Point3dClassifyOptions::default(),
                );
                (format!("{r:?} {pc:?}"), pc.point_class())
            })
            .collect();
        (classes, k.work_counters.loop_walks())
    };
    let (left_out, fewer) = classify(true);
    let (walked, every) = classify(false);
    for ((p, a), b) in points.iter().zip(&left_out).zip(&walked) {
        assert_eq!(a, b, "at {p:?}");
    }
    // the points take every class the face has: in it, on an edge, outside it
    for class in [
        PointClassType::Face,
        PointClassType::Edge,
        PointClassType::Unknown,
    ] {
        assert!(walked.iter().any(|c| c.1 == class), "{class:?}");
    }
    println!(
        "{} points: {fewer} loop walks, {every} walking every loop",
        points.len()
    );
    assert!(fewer < every / 4, "{fewer} of {every}");
}

/// The plate with its `n` x `n` holes extruded 12 high in one sweep (`extrude_region` of
/// the outline and the hole circles, as a sketch and an extrude make it, with every fix
/// on as SolidCraft runs): checks its topology and its exact volume, and returns the loop
/// walks it took. Both caps are made as [`plate_in_one_call_walks`]' plate, and the rest
/// of the sweep walks four loops whatever the holes.
fn plate_extruded_walks(n: u32) -> u64 {
    use solidcore::eval::Frame;
    use solidcore::kernel::UpstreamFixes;
    use solidcore::mass::integrator::properties::brep_volume_default;
    use solidcore::math::Point2;
    use solidcore::prism::extrude::extrude_region;
    use solidcore::prism::profile::{Loop2, Region2, Seg2};

    let mut k = Kernel::new(&solidcore::kernel::KernelOptions::default());
    k.memoize_curve_caches = true; // the count is the shortcut's, with the memo on
    k.fixes = UpstreamFixes::all();
    let w = PITCH * f64::from(n + 1);
    let q = Point2::new;
    let corners = [q(0.0, 0.0), q(w, 0.0), q(w, w), q(0.0, w)];
    let outer = Loop2 {
        segs: (0..4)
            .map(|i| Seg2::Line {
                a: corners[i],
                b: corners[(i + 1) % 4],
            })
            .collect(),
    };
    let mut holes = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let center = q(PITCH * f64::from(i + 1), PITCH * f64::from(j + 1));
            let circle = Loop2 {
                segs: vec![Seg2::Arc {
                    center,
                    radius: RADIUS,
                    start: 0.0,
                    sweep: 2.0 * PI,
                }],
            };
            holes.push(circle.reversed());
        }
    }
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let t0 = Instant::now();
    k.work_counters.reset();
    let mut body = extrude_region(&mut k, &frame, &Region2 { outer, holes }, 0.0, 12.0).unwrap();
    let seconds = t0.elapsed().as_secs_f64();
    let walks = k.work_counters.loop_walks();
    let holes = n * n;
    // the caps, the four sides and each hole's wall, one face closed by a seam edge
    // between its two circles (V - E + F - (L - F) = 2 (1 - genus), genus = holes)
    let counts = (
        body.face_list().len(),
        body.edge_list().len(),
        body.loops().iter().count(),
        body.vertex_list().len(),
    );
    let expected = |a: u32, b: u32| (a * holes + b) as usize;
    assert_eq!(
        counts,
        (
            expected(1, 6),
            expected(3, 12),
            expected(3, 6),
            expected(2, 8)
        )
    );
    let volume = brep_volume_default(&k, &mut body, 1e-9).unwrap();
    let exact = 12.0 * (w * w - f64::from(holes) * PI * RADIUS * RADIUS);
    println!("plate with {holes} holes extruded: {seconds:.3} s, {walks} loop walks");
    assert!(
        (volume - exact).abs() <= 1e-7 * exact,
        "volume {volume}, exact {exact}"
    );
    walks
}

#[test]
fn an_extruded_plate_walks_each_hole_a_fixed_number_of_times() {
    assert_eq!(plate_extruded_walks(8), 2 * 3 * 64 + 4);
    assert_eq!(plate_extruded_walks(16), 2 * 3 * 256 + 4);
}

/// The solid plate, 12 thick, minus `n` x `n` cylinders r 4 through it on the 20 mm
/// pitch, in one `boolean_lists` call with SolidCraft's fixes: checks the cut (a wall
/// for each hole, three edges for each hole, the exact volume) and returns the faces its
/// shell traversals marked and the point solves it ran of a proto vertex against a proto
/// edge.
fn plate_cut_counts(n: u32) -> (u64, u64) {
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (w, thick, radius) = (PITCH * f64::from(n), 12.0, 4.0);
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), w, w, thick).unwrap();
    let mut tools = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (PITCH * (f64::from(i) + 0.5), PITCH * (f64::from(j) + 0.5));
            let base = Point3::new(x, y, -1.0);
            tools.push(create_cylinder(&mut k, base, radius, thick + 2.0).unwrap());
        }
    }
    let holes = (n * n) as usize;
    k.work_counters.reset();
    let mut cut = boolean_lists(&mut k, &[plate], &[], &tools, &[], 3)
        .unwrap()
        .breps;
    let marked = k.work_counters.shell_traversal_faces();
    let solves = k.work_counters.proto_vertex_point_solves();
    assert_eq!(cut.len(), 1);
    let cut = &mut cut[0];
    assert_eq!(p1::faces(cut, None).unwrap().len(), holes + 6);
    assert_eq!(p1::edges(cut, None).unwrap().len(), 3 * holes + 12);
    let volume = brep_volume_default(&k, cut, 1e-6).unwrap();
    let exact = w * w * thick - holes as f64 * PI * radius * radius * thick;
    println!("plate minus {holes} cylinders: volume {volume:.6}, exact {exact:.6}");
    println!("  {marked} faces marked by shell traversals");
    println!("  {solves} point solves of a proto vertex against a proto edge");
    assert!(
        (volume - exact).abs() <= 1e-6 * exact,
        "volume {volume}, exact {exact}"
    );
    (marked, solves)
}

/// The cut deletes the two discs each cylinder cuts out of the plate's top and bottom
/// (plus the cylinders' end caps) in one batch per operand, then reconciles each
/// surviving shell once: 6 surviving plate faces plus N surviving cylinder walls = N + 6
/// faces marked (31 for 25 holes, 106 for 100 holes). Per-face BFS early-exit marked
/// 2 N (50 and 200), and walking on over the rest of the shell marked
/// (7/2) N^2 + (23/2) N faces: 2475 for 25 holes and 36150 for 100.
#[test]
fn plate_cut_marks_one_face_for_each_face_it_deletes() {
    let marked = (plate_cut_counts(5).0, plate_cut_counts(10).0);
    assert_eq!(marked, (25 + 6, 100 + 6));
}

/// Each cylinder meets the plate's top and bottom in a circle: a closed proto edge that
/// starts and ends at its one proto vertex, 2 N of each for N holes. The boolean removes
/// a proto vertex lying on a proto edge only when it has no proto edges of its own, and
/// here every proto vertex has one, so nothing can be removed and no point solve is
/// needed: 0 and 0. Solving each proto vertex against every other proto edge ran
/// 4 N^2 - 2 N solves: 2450 for 25 holes and 39800 for 100.
#[test]
fn plate_cut_solves_no_proto_vertex_that_has_proto_edges() {
    let solves = (plate_cut_counts(5).1, plate_cut_counts(10).1);
    assert_eq!(solves, (0, 0));
}

/// Not the fork's: the solid plate, 12 thick, minus `n` x `n` hexagonal prisms through it on
/// the 20 mm pitch (corners at radius 4), in one `boolean_lists` call with SolidCraft's fixes:
/// checks the cut (six walls for each hole, three edges for each wall, the exact volume) and
/// returns the plane faces it boxed for the plane strip test
/// ([`solidcore::kernel::WorkCounters::plane_strip_boxes`]).
fn hexagon_cut_boxes(n: u32) -> u64 {
    use solidcore::eval::Frame;
    use solidcore::math::Point2;
    use solidcore::prism::extrude::extrude_region;
    use solidcore::prism::profile::{Loop2, Region2, Seg2};

    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (w, thick, radius) = (PITCH * f64::from(n), 12.0, 4.0);
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), w, w, thick).unwrap();
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let mut tools = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (PITCH * (f64::from(i) + 0.5), PITCH * (f64::from(j) + 0.5));
            let corners: Vec<Point2> = (0..6)
                .map(|c| {
                    let (sin, cos) = det::sin_cos(f64::from(c) * PI / 3.0);
                    Point2::new(x + radius * cos, y + radius * sin)
                })
                .collect();
            let outer = Loop2 {
                segs: (0..6)
                    .map(|c| Seg2::Line {
                        a: corners[c],
                        b: corners[(c + 1) % 6],
                    })
                    .collect(),
            };
            let cell = Region2 {
                outer,
                holes: Vec::new(),
            };
            tools.push(extrude_region(&mut k, &frame, &cell, -1.0, thick + 1.0).unwrap());
        }
    }
    let holes = (n * n) as usize;
    k.work_counters.reset();
    let mut cut = boolean_lists(&mut k, &[plate], &[], &tools, &[], 3)
        .unwrap()
        .breps;
    let boxes = k.work_counters.plane_strip_boxes();
    assert_eq!(cut.len(), 1);
    let cut = &mut cut[0];
    assert_eq!(p1::faces(cut, None).unwrap().len(), 6 * holes + 6);
    assert_eq!(p1::edges(cut, None).unwrap().len(), 18 * holes + 12);
    let volume = brep_volume_default(&k, cut, 1e-6).unwrap();
    // a regular hexagon with corners at radius r covers 3 sqrt(3) / 2 r^2
    let hexagon = 1.5 * 3.0_f64.sqrt() * radius * radius;
    let exact = thick * (w * w - holes as f64 * hexagon);
    println!("plate minus {holes} hexagons: volume {volume:.6}, exact {exact:.6}");
    println!("  {boxes} plane faces boxed for the strip test");
    assert!(
        (volume - exact).abs() <= 1e-6 * exact,
        "volume {volume}, exact {exact}"
    );
    boxes
}

/// Each wall of a cell copied into the plate is asked whether it is a strip along one of the
/// plate's plane faces, the walls copied before it among them. It can only be one along a
/// plane every corner of it lies on within the tolerance, and no wall here has such a face, so
/// none is boxed: 0 and 0. Boxing every face that crosses the wall's plane and faces its way
/// first boxed two of the six walls of each hole copied before, about 6 N^2 for N holes, so
/// a body perforated many times took longer for every cell it already had
/// (tangency-labs/solidcraft#33108).
#[test]
fn a_hexagon_cut_boxes_no_wall_that_is_no_strip() {
    let boxes = [3, 6].map(hexagon_cut_boxes);
    assert_eq!(boxes, [0, 0]);
}

// ---- the plate as a solid, cut a group of holes at a time ---------------------------------

/// The solid version, as SolidCraft cuts a pattern of holes: a 2 mm plate with `n` x `n`
/// holes r 0.5 on a 2.54 mm pitch, cut as cylinders a group of 8 at a time, one group after
/// another, then checked. Returns the drops of the plate's vertices onto the curves the cuts
/// classify on its faces.
///
/// A vertex can only meet a curve within the drop's tolerance, and a hole's circles lie far
/// from the vertices of the holes cut before: only the 2 drops of each hole's own cut are
/// solved, 32 and 72 for 16 and 36 holes, where every curve used to be dropped onto every
/// vertex in the plate, 352 and 1528, growing with the square of the holes. The plate keeps
/// one cylinder face per hole and checks clean either way.
fn solid_plate_vertex_drops(n: u32) -> u64 {
    const HOLE: f64 = 0.5;
    const STEP: f64 = 2.54;
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    k.memoize_curve_caches = true; // the count is the shortcut's, with the memo on
    let w = STEP * f64::from(n + 1);
    let mut plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), w, w, 2.0).unwrap();
    let holes: Vec<Brep> = (0..n * n)
        .map(|i| {
            let (x, y) = (STEP * f64::from(i % n + 1), STEP * f64::from(i / n + 1));
            create_cylinder(&mut k, Point3::new(x, y, -1.0), HOLE, 4.0).unwrap()
        })
        .collect();
    k.work_counters.reset();
    let mut holes = holes.into_iter();
    loop {
        let group: Vec<Brep> = holes.by_ref().take(8).collect();
        let mut group = group.into_iter();
        let Some(first) = group.next() else { break };
        let tool = group.fold(first, |a, b| boolean_union(&mut k, a, b).unwrap());
        plate = boolean_3d(&mut k, plate, tool, BooleanOperation::Difference)
            .unwrap()
            .result;
    }
    plate.use_arena_naming().unwrap();
    let lines = check_brep(&mut k, &mut plate, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    assert!(is_manifold_solid(&plate).unwrap());
    assert_eq!(plate.face_list().len(), 6 + (n * n) as usize);
    let drops = k.work_counters.vertex_drops();
    println!("solid plate with {} holes: {drops} vertex drops", n * n);
    drops
}

#[test]
fn a_solid_plate_cut_a_group_at_a_time_drops_only_its_own_vertices() {
    assert_eq!(solid_plate_vertex_drops(4), 32);
    assert_eq!(solid_plate_vertex_drops(6), 72);
}

// ---- a plate joined onto its own top: one face meeting many ------------------------------

/// The plate with `n` x `n` holes extruded from `z0` to `z1` (as [`plate_extruded_walks`]'
/// plate, with every fix on as SolidCraft runs).
fn plate_prism(k: &mut Kernel, n: u32, z0: f64, z1: f64) -> Brep {
    use solidcore::eval::Frame;
    use solidcore::math::Point2;
    use solidcore::prism::extrude::extrude_region;
    use solidcore::prism::profile::{Loop2, Region2, Seg2};

    let w = PITCH * f64::from(n + 1);
    let q = Point2::new;
    let corners = [q(0.0, 0.0), q(w, 0.0), q(w, w), q(0.0, w)];
    let outer = Loop2 {
        segs: (0..4)
            .map(|i| Seg2::Line {
                a: corners[i],
                b: corners[(i + 1) % 4],
            })
            .collect(),
    };
    let holes = (0..n * n)
        .map(|i| {
            let center = q(PITCH * f64::from(i % n + 1), PITCH * f64::from(i / n + 1));
            Loop2 {
                segs: vec![Seg2::Arc {
                    center,
                    radius: RADIUS,
                    start: 0.0,
                    sweep: 2.0 * PI,
                }],
            }
            .reversed()
        })
        .collect();
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    extrude_region(k, &frame, &Region2 { outer, holes }, z0, z1).unwrap()
}

/// The plate with `n` x `n` holes, 12 thick, and the same plate stacked on its top, 12
/// more, joined in one boolean (as an extrude of the top face that joins): checks the
/// join's exact volume and returns the seam and pole tests it ran
/// ([`solidcore::kernel::WorkCounters::seam_tests`]).
///
/// The face the two plates share has an edge for each hole and no seam: each plate's side
/// of it is scanned for one once, not once for every face it meets, and the curves on it
/// ask nothing more. The count left grows as the holes, 47 for each hole and 40 more: 228
/// and 792 for 4 and 16 holes (a hole's wall closes on itself across a seam, so the curves
/// on it still ask about its edges and vertices). Asking, for every curve on the shared
/// face, about every edge and vertex of it ran 14 N^2 + 163 N + 416 tests for N holes:
/// 1292 and 6608, and 24428 for 36 (#18705).
fn stacked_plate_seam_tests(n: u32) -> u64 {
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let below = plate_prism(&mut k, n, 0.0, 12.0);
    let above = plate_prism(&mut k, n, 12.0, 24.0);
    let t0 = Instant::now();
    k.work_counters.reset();
    let mut joined = boolean_union(&mut k, below, above).unwrap();
    let seconds = t0.elapsed().as_secs_f64();
    let tests = k.work_counters.seam_tests();
    let pairs = k.work_counters.face_pairs();
    let w = PITCH * f64::from(n + 1);
    let holes = n * n;
    let volume = brep_volume_default(&k, &mut joined, 1e-9).unwrap();
    let exact = 24.0 * (w * w - f64::from(holes) * PI * RADIUS * RADIUS);
    println!(
        "plate with {holes} holes joined onto its top: {seconds:.3} s, {pairs} face pairs, \
         {tests} seam and pole tests, faces {}, edges {}",
        joined.face_list().len(),
        joined.edge_list().len()
    );
    assert!(
        (volume - exact).abs() <= 1e-7 * exact,
        "volume {volume}, exact {exact}"
    );
    tests
}

#[test]
fn a_plate_joined_onto_its_top_tests_each_face_for_a_seam_once() {
    let counts = [2, 4].map(stacked_plate_seam_tests);
    assert_eq!(counts, [47 * 4 + 40, 47 * 16 + 40]);
}

/// Not the fork's: the strips of an `n` x `n` woven grid, `w` wide and `2 w` apart on
/// z = 0, those along x 1 high and those along y 2 high, united into one body.
fn woven_grid(k: &mut Kernel, n: u32, w: f64) -> Brep {
    let length = 2.0 * w * f64::from(n);
    let mut all: Option<Brep> = None;
    for i in 0..n {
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

/// Not the fork's: a strip `w` wide across [`woven_grid`] on its diagonal, standing on
/// z = 0: its sides are planes, its top a cubic B-spline that waves between 1.4 and 2.6
/// high, so it runs over the grid's strips of height 1 and dips into those of height 2.
fn diagonal_wavy_strip(k: &mut Kernel, n: u32, w: f64) -> Brep {
    use solidcore::primitive::api_curves::create_curve;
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
    let across = Vec3::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0);
    create_linear_sweep(k, &refs, across, w, true).unwrap()
}

/// Not the fork's: the union of [`woven_grid`] with [`diagonal_wavy_strip`], checked
/// valid at Level 2: the face pairs it visits and those it intersects
/// ([`solidcore::kernel::WorkCounters::face_pairs`],
/// [`solidcore::kernel::WorkCounters::face_intersections`]), its faces, edges and
/// vertices, and its volume.
fn grid_and_strip_union(n: u32) -> (u64, u64, [usize; 3], f64) {
    let mut k = Kernel::default();
    let w = 1.0;
    let grid = woven_grid(&mut k, n, w);
    let strip = diagonal_wavy_strip(&mut k, n, w);
    k.work_counters.reset();
    let mut u = boolean_union(&mut k, grid, strip).unwrap();
    let (pairs, intersected) = (
        k.work_counters.face_pairs(),
        k.work_counters.face_intersections(),
    );
    let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{n} x {n}: {lines:?}");
    let topology = [
        p1::faces(&u, None).unwrap().len(),
        p1::edges(&u, None).unwrap().len(),
        p1::vertices(&u, None).unwrap().len(),
    ];
    let volume = brep_volume_default(&k, &mut u, 1e-9).unwrap();
    println!("{n} x {n} grid and a diagonal strip: {pairs} face pairs, {intersected} intersected, faces, edges, vertices {topology:?}, volume {volume:?}");
    (pairs, intersected, topology, volume)
}

/// Not the fork's: a strip across a woven grid on its diagonal, as the strips of a woven
/// panel cross the grid of the others. The boxes of its long faces, two planes on the
/// diagonal and a waving B-spline top, hold most of the grid, so WR-527's box test leaves
/// most of the grid's faces paired with them: 189 and 625 pairs for 4 x 4 and 8 x 8
/// strips, every one of which was intersected. Exact tests now show most of them apart: a
/// face's box wholly on one side of the other's plane, two planar faces whose edges near
/// each other's plane lie apart, a curved face whose control net's spans all lie away from
/// the other face. 82 and 166 are intersected, about twice for twice the strip's length.
///
/// The union is the one the boolean makes without those tests, every pair intersected:
/// valid, 91 faces, 289 edges and 191 vertices and 90.2478725649763 of volume for 4 x 4,
/// 271, 945 and 627 and 339.5719887040468 for 8 x 8. A pair the tests showed apart wrongly
/// would leave an intersection out and change them.
#[test]
fn a_strip_across_a_woven_grid_intersects_only_the_faces_it_comes_near() {
    let unions = [4, 8].map(grid_and_strip_union);
    assert_eq!(unions.map(|u| (u.0, u.1)), [(189, 82), (625, 166)]);
    assert_eq!(unions.map(|u| u.2), [[91, 289, 191], [271, 945, 627]]);
    for (u, reference) in unions.iter().zip([90.2478725649763, 339.5719887040468]) {
        assert!(
            (u.3 - reference).abs() <= 1e-12 * reference,
            "volume {}, without the tests {reference}",
            u.3
        );
    }
}

// ---- a gear: a ring of teeth joined onto a blank in one union --------------------------

/// The work a gear's union takes: a blank cylinder of radius `z - 2.5` (module 2), 10
/// thick, and `z` teeth, each a quadrilateral from 1 inside the blank's rim to the tip
/// circle `z + 2` extruded through the blank's thickness, all joined in one
/// [`union_all_breps`] (the joined circular pattern of #12063). Checks the union's exact
/// volume and returns the inner loops it classified
/// ([`solidcore::kernel::WorkCounters::loops_classified`]).
///
/// Each tooth's root lies on the blank's caps as an inner loop until the cut that joins
/// it to the rim takes a small piece off the cap; the rest of the cap, with every other
/// tooth's loop, is the new face. The new face's box holds every loop, so WR-527's box
/// test skipped none: each cut classified every loop left on the cap and moved it, 228,
/// 936 and 4152 loops for 12, 24 and 48 teeth, about z²·1.8. The kept piece's box holds
/// none of them, so they move unclassified.
fn gear_union_loops_classified(z: u32) -> u64 {
    use solidcore::boolean::api_brep::union_all_breps;
    use solidcore::eval::Frame;
    use solidcore::math::Point2;
    use solidcore::prism::extrude::extrude_region;
    use solidcore::prism::profile::{Loop2, Region2, Seg2};

    let mut k = Kernel::new(&solidcore::kernel::KernelOptions::default());
    k.fixes = UpstreamFixes::all();
    let (thickness, zf) = (10.0, f64::from(z));
    let (rf, ra) = (zf - 2.5, zf + 2.0);
    let r0 = rf - 1.0;
    let (wr, wt) = (0.30 * 2.0 * PI / zf, 0.12 * 2.0 * PI / zf);
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let polygon = |points: &[Point2]| Loop2 {
        segs: (0..points.len())
            .map(|i| Seg2::Line {
                a: points[i],
                b: points[(i + 1) % points.len()],
            })
            .collect(),
    };
    let blank = Loop2 {
        segs: vec![Seg2::Arc {
            center: Point2::new(0.0, 0.0),
            radius: rf,
            start: 0.0,
            sweep: 2.0 * PI,
        }],
    };
    let mut bodies = vec![extrude_region(
        &mut k,
        &frame,
        &Region2 {
            outer: blank,
            holes: vec![],
        },
        0.0,
        thickness,
    )
    .unwrap()];
    for j in 0..z {
        let at = 2.0 * PI * f64::from(j) / zf;
        let polar = |r: f64, a: f64| Point2::new(r * det::cos(at + a), r * det::sin(at + a));
        let tooth = polygon(&[polar(r0, -wr), polar(ra, -wt), polar(ra, wt), polar(r0, wr)]);
        bodies.push(
            extrude_region(
                &mut k,
                &frame,
                &Region2 {
                    outer: tooth,
                    holes: vec![],
                },
                0.0,
                thickness,
            )
            .unwrap(),
        );
    }
    let t0 = Instant::now();
    k.work_counters.reset();
    let mut gear = union_all_breps(&mut k, bodies).unwrap().unwrap();
    let seconds = t0.elapsed().as_secs_f64();
    let loops = k.work_counters.loops_classified();
    // a tooth's section outside the blank: the quadrilateral less its part in the disk,
    // the polygon from the root corners to where the flanks cross the rim, and the
    // circular segment over the rim between those crossings
    let flank_crossing = |a0: f64, a1: f64| {
        let (p, q) = (
            (r0 * det::cos(a0), r0 * det::sin(a0)),
            (ra * det::cos(a1), ra * det::sin(a1)),
        );
        let d = (q.0 - p.0, q.1 - p.1);
        let (aa, bb, cc) = (
            d.0 * d.0 + d.1 * d.1,
            2.0 * (p.0 * d.0 + p.1 * d.1),
            p.0 * p.0 + p.1 * p.1 - rf * rf,
        );
        let t = (-bb + (bb * bb - 4.0 * aa * cc).sqrt()) / (2.0 * aa);
        (p.0 + t * d.0, p.1 + t * d.1)
    };
    let shoelace = |pts: &[(f64, f64)]| {
        0.5 * (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                a.0 * b.1 - a.1 * b.0
            })
            .sum::<f64>()
    };
    let (c0, c1) = (flank_crossing(-wr, -wt), flank_crossing(wr, wt));
    let quad = shoelace(&[
        (r0 * det::cos(-wr), r0 * det::sin(-wr)),
        (ra * det::cos(-wt), ra * det::sin(-wt)),
        (ra * det::cos(wt), ra * det::sin(wt)),
        (r0 * det::cos(wr), r0 * det::sin(wr)),
    ]);
    let inside_polygon = shoelace(&[
        (r0 * det::cos(-wr), r0 * det::sin(-wr)),
        c0,
        c1,
        (r0 * det::cos(wr), r0 * det::sin(wr)),
    ]);
    let theta = det::atan2(c1.1, c1.0) - det::atan2(c0.1, c0.0);
    let segment = 0.5 * rf * rf * (theta - det::sin(theta));
    let exact = thickness * (PI * rf * rf + zf * (quad - inside_polygon - segment));
    let volume = brep_volume_default(&k, &mut gear, 1e-9).unwrap();
    println!("gear with {z} teeth: {seconds:.3} s, {loops} inner loops classified");
    assert!(
        (volume - exact).abs() <= 1e-7 * exact,
        "volume {volume}, exact {exact}"
    );
    loops
}

#[test]
fn a_gear_union_classifies_no_tooth_root_loop() {
    assert_eq!([12, 24, 48].map(gear_union_loops_classified), [0, 0, 0]);
}

/// Not the fork's: the UV trims built while [`woven_grid`] and [`diagonal_wavy_strip`] unite
/// ([`solidcore::kernel::WorkCounters::uv_trim_builds`]), after checking the union is the one
/// [`grid_and_strip_union`] pins.
fn grid_and_strip_trim_builds(n: u32) -> u64 {
    let mut k = Kernel::default();
    let w = 1.0;
    let grid = woven_grid(&mut k, n, w);
    let strip = diagonal_wavy_strip(&mut k, n, w);
    k.work_counters.reset();
    let u = boolean_union(&mut k, grid, strip).unwrap();
    let built = k.work_counters.uv_trim_builds();
    let topology = [
        p1::faces(&u, None).unwrap().len(),
        p1::edges(&u, None).unwrap().len(),
        p1::vertices(&u, None).unwrap().len(),
    ];
    println!("{n} x {n} grid and a diagonal strip: {built} UV trims built, faces, edges, vertices {topology:?}");
    assert_eq!(
        topology,
        if n == 4 {
            [91, 289, 191]
        } else {
            [271, 945, 627]
        }
    );
    built
}

/// Not the fork's: the union's cleanup merges the pieces of each grid wall the strip split
/// back into one face, one piece at a time, each merge asking whether the face's plane covers
/// the next piece. Each cover drops points of the piece on the plane; when the drop tested each
/// against the trims of the face, which the merge before had deleted, every cover built the
/// whole merged face's UV trims again, growing with the square of the pieces. The cover now
/// works out a plane's foot directly, so the counts stay at 321 and 1155 for 4 x 4 and 8 x 8
/// strips: the trims the intersections and the merges themselves make.
#[test]
fn a_strip_across_a_woven_grid_merges_its_walls_back_without_rebuilding_their_trims() {
    let counts = [4, 8].map(grid_and_strip_trim_builds);
    assert_eq!(counts, [321, 1155]);
}

// ---- a spline wall with many holes ------------------------------------------------------

/// The work of cutting `n` x `rows` square holes, 2 wide on a 6 and a 4 pitch, through a
/// slab's spline wall in one boolean (#36481). The slab is 60 long, its wall the cubic
/// `y = 10 + 18 t - 54 t^2 + 36 t^3`, `x = 60 t`; the cutters start at y = 5 inside it. Checks
/// the exact volume and returns the inner loops classified.
///
/// Each hole imprinted in the wall was classified against every hole there before it, for a
/// spline surface had no box test: n rows (n rows - 1) / 2 loops at the least.
fn spline_wall_loops_classified(n: u32, rows: u32) -> u64 {
    use solidcore::boolean::api_brep::combine_disjoint_breps;
    use solidcore::eval::Frame;
    use solidcore::math::Point2;
    use solidcore::prism::extrude::extrude_region;
    use solidcore::prism::profile::{Loop2, Region2, Seg2};

    let mut k = Kernel::default();
    let height = 4.0 * f64::from(rows);
    let (p, q, r, s) = (
        Point2::new(0.0, 0.0),
        Point2::new(60.0, 0.0),
        Point2::new(60.0, 10.0),
        Point2::new(0.0, 10.0),
    );
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: p, b: q },
            Seg2::Line { a: q, b: r },
            Seg2::Cubic {
                p0: r,
                p1: Point2::new(40.0, 4.0),
                p2: Point2::new(20.0, 16.0),
                p3: s,
            },
            Seg2::Line { a: s, b: p },
        ],
    };
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let region = Region2 {
        outer,
        holes: vec![],
    };
    let slab = extrude_region(&mut k, &frame, &region, 0.0, height).unwrap();
    // the integral of the wall's y over x from 0
    let area = |x: f64| {
        let t = x / 60.0;
        60.0 * t * (10.0 + t * (9.0 + t * (-18.0 + t * 9.0)))
    };
    let mut exact = area(60.0) * height;
    let mut cutters = Vec::new();
    for i in 0..n {
        let x = 2.0 + 6.0 * f64::from(i);
        for j in 0..rows {
            let at = Vec3::new(x, 5.0, 1.0 + 4.0 * f64::from(j));
            cutters.push(create_box(&mut k, at, 2.0, 15.0, 2.0).unwrap());
            exact -= 2.0 * (area(x + 2.0) - area(x) - 2.0 * 5.0);
        }
    }
    let cutters = combine_disjoint_breps(&mut k, cutters).unwrap();
    k.work_counters.reset();
    let mut cut = boolean_3d(&mut k, slab, cutters, BooleanOperation::Difference)
        .unwrap()
        .result;
    let loops = k.work_counters.loops_classified();
    let volume = brep_volume_default(&k, &mut cut, 1e-9).unwrap();
    assert!(
        (volume - exact).abs() <= 1e-7 * exact,
        "volume {volume}, exact {exact}"
    );
    assert_eq!(
        cut.face_list().len(),
        6 + 5 * (n * rows) as usize,
        "each hole has four sides and a floor"
    );
    loops
}

#[test]
fn holes_through_a_spline_wall_classify_no_loop() {
    assert_eq!(
        [(4, 1), (8, 2)].map(|(n, rows)| spline_wall_loops_classified(n, rows)),
        [0, 0]
    );
}
