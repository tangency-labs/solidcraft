//! A joint sweep measures the copies it posed for the boxes instead of posing every position a
//! second time (#28216). The command is checked against the code it replaced, kept below as
//! [`old_sweep_clearance`], to the bit: same replies, same errors.

use super::*;

const SWEEP: &str = "inspect.sweep_clearance";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn occurrence(s: &Session, name: &str) -> u64 {
    s.doc.occurrence_of(s.doc.find_component(name).unwrap()).unwrap().id
}

fn joint(s: &Session, name: &str) -> u64 {
    s.doc.assembly.joints.iter().find(|j| j.name == name).unwrap().id
}

/// #39282: when the measurements run out before the least gap is settled, the reply gives the range
/// it lies in and is not certain, and nothing is said to be clear. A 10 mm cube is slid along
/// (1, 1, 0) past a post of radius 5 about (53, 32). Its corner that starts at (10, 0) keeps
/// (53 - 10 - 32) / √2 = 7.778 mm to the side of the post's axis, so it comes within 2.778 mm of the
/// post, at (53 - 10 + 32) / √2 = 53.03. No box is square to that way, so boxes do not tell. The six
/// positions of a step of 20 mm leave six of the twelve measurements for the stretches between them.
#[test]
fn measurements_that_run_out_leave_a_range() {
    let mut s = Session::default();
    block(&mut s, "Carriage", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Column"}));
    run(&mut s, "solid.cylinder", json!({"base": [53, 32, 0], "radius": 5, "height": 10, "body_name": "Post"}));
    let o = occurrence(&s, "Carriage");
    let p = json!({"occurrence": o, "direction": [1, 1, 0], "from": 0, "to": 100, "step": 20, "clearance": 4, "gap_tolerance": 0.01});
    let want = 11.0 / 2.0_f64.sqrt() - 5.0;
    let range = |r: &Value| (r["pairs"][0]["min_clearance_at_least"].as_f64().unwrap(), r["pairs"][0]["min_clearance"].as_f64().unwrap());
    let limit = pose_counts::MeasurementLimitGuard::set(12);
    let r = run(&mut s, SWEEP, p.clone());
    let (floor, least) = range(&r);
    let pair = &r["pairs"][0];
    assert_eq!((&r["certain"], &pair["certain"]), (&json!(false), &json!(false)), "{r}");
    assert!(floor <= want && want <= least + 1e-6 && least - floor > 0.01, "{r}");
    assert!(pair["uncertain"].as_str().unwrap().contains("ran out"), "{r}");
    assert!(r["sampling"].as_str().unwrap().contains("not every pair is settled"), "{r}");
    assert!(r["measurements"].as_u64().unwrap() <= 12, "{r}");
    drop(limit);
    let r = run(&mut s, SWEEP, p);
    let (floor, least) = range(&r);
    assert_eq!((&r["certain"], &r["pairs"][0]["certain"]), (&json!(true), &json!(true)), "with enough of them: {r}");
    assert!(floor <= want + 1e-6 && want <= least + 1e-6 && least - floor <= 0.01 + 1e-5, "{r}");
}

/// Measurements that run out before a stretch too close at both ends is halved leave it open: the
/// pair may come free in it. `BB` slid 12 to 28 mm toward `BA` is in it all the way (from 10 to
/// 30). One measurement for the first gap and one at each end are all there are. With enough of
/// them the 16 mm are halved to pieces of 2, ten times the tolerance.
#[test]
fn measurements_that_run_out_in_a_stretch_too_close_leave_it_open() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 12, "to": 28, "step": 16, "against": ["BA"], "gap_tolerance": 0.2});
    let limit = pose_counts::MeasurementLimitGuard::set(3);
    let r = run(&mut s, SWEEP, p.clone());
    let pair = &r["pairs"][0];
    assert_eq!((&pair["min_clearance"], &pair["too_close"]), (&json!(0.0), &json!([[12.0, 28.0]])), "{r}");
    assert_eq!((&r["certain"], &pair["certain"]), (&json!(false), &json!(false)), "{r}");
    assert!(pair["uncertain"].as_str().unwrap().contains("may come free"), "{r}");
    assert!(r["measurements"].as_u64().unwrap() <= 3, "{r}");
    drop(limit);
    let r = run(&mut s, SWEEP, p);
    assert_eq!((&r["certain"], &r["pairs"][0]["too_close"]), (&json!(true), &json!([[12.0, 28.0]])), "with enough of them: {r}");
}

/// Measurements that run out before the first position of the least gap is found leave `at` open. A
/// cube (x and y 0 to 10) slides 100 mm along x beside a rail that starts at x 11, y 11. At 0 they are
/// √2 mm apart, corner to corner, and from 1 on 1 mm. Their boxes, some 0.00002 mm larger each than the
/// bodies, show that they come no nearer, so only that place is left to look for: with nothing to spend
/// on it, `at` is 100, the end of the step.
#[test]
fn measurements_that_run_out_before_the_first_position_of_the_least_gap_leave_it_open() {
    let mut s = Session::default();
    block(&mut s, "Carriage", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Bed"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 10, "height": 10, "corner": [11, 11, 0], "body_name": "Rail"}));
    let o = occurrence(&s, "Carriage");
    let p = json!({"occurrence": o, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 100, "gap_tolerance": 0.01});
    let is = |v: &Value, want: f64, by: f64| (v.as_f64().unwrap() - want).abs() <= by;
    let limit = pose_counts::MeasurementLimitGuard::set(0);
    let r = run(&mut s, SWEEP, p.clone());
    let pair = &r["pairs"][0];
    assert!(is(&pair["min_clearance"], 1.0, 1e-6) && is(&pair["min_clearance_at_least"], 1.0, 1e-4), "{r}");
    assert_eq!((&pair["at"], &r["certain"], &pair["certain"]), (&json!(100.0), &json!(false), &json!(false)), "{r}");
    assert!(pair["uncertain"].as_str().unwrap().contains("before `at`"), "{r}");
    drop(limit);
    let r = run(&mut s, SWEEP, p);
    let pair = &r["pairs"][0];
    assert!(is(&pair["min_clearance"], 1.0, 1e-6) && is(&pair["at"], 1.0, 0.01), "with enough of them: {r}");
    assert_eq!((&r["certain"], &pair["certain"]), (&json!(true), &json!(true)), "with enough of them: {r}");
}

/// Two solids whose gap only their display triangles gave are not measured there, and never
/// certain, though the positions beside it show that nothing was missed. A 10 mm cube slides along
/// x past a post of radius 5 about (53, 18), 18 - 10 - 5 = 3 mm away. At 0 it is
/// √(43² + 8²) - 5 = 38.7 mm away, the only gap measured past 38: at 15, halfway to the next
/// position, it is √(28² + 8²) - 5 = 24.1, so it was no nearer than 24.1 - 15 = 9.1 before.
#[test]
fn a_gap_of_two_solids_on_their_display_triangles_is_not_measured() {
    let mut s = Session::default();
    block(&mut s, "Carriage", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Column"}));
    run(&mut s, "solid.cylinder", json!({"base": [53, 18, 0], "radius": 5, "height": 10, "body_name": "Post"}));
    let o = occurrence(&s, "Carriage");
    let p = json!({"occurrence": o, "direction": [1, 0, 0], "from": 0, "to": 60, "step": 30, "clearance": 4, "gap_tolerance": 0.01});
    let whole = run(&mut s, SWEEP, p.clone());
    assert_eq!((&whole["certain"], &whole["unchecked"]), (&json!(true), &json!([])), "{whole}");
    let _display = pose_counts::DisplayGapGuard::past(38.0);
    let r = run(&mut s, SWEEP, p);
    let (pair, all) = (&r["pairs"][0], &whole["pairs"][0]);
    assert_eq!((&pair["unchecked_steps"], &pair["certain"], &r["certain"]), (&json!(1), &json!(false), &json!(false)), "{r}");
    assert!(pair["uncertain"].as_str().unwrap().contains("could not be measured"), "{r}");
    assert_eq!((&r["unchecked"][0]["a"], &r["unchecked"][0]["b"], pair.get("exact")), (&json!("Block"), &json!("Post"), None), "{r}");
    assert_eq!((&pair["min_clearance"], &pair["too_close"]), (&all["min_clearance"], &all["too_close"]), "{r}");
}

/// A position that cannot be measured while the first contact is refined leaves the pair unsettled,
/// like one the search between the positions meets. `BB` slides 12 mm toward `BA`, 10 mm away:
/// they touch at 10 and overlap past it. Without `contact_tolerance` the search settles it, which
/// takes one measurement a reply; those are all that are answered next.
#[test]
fn a_first_contact_that_cannot_be_refined_is_not_certain() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    let mut p = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 12, "step": 12, "against": ["BA"], "gap_tolerance": 0.1});
    let settled = run(&mut s, SWEEP, p.clone());
    let answered = settled["measurements"].as_u64().unwrap() as usize;
    assert_eq!((&settled["certain"], &settled["unchecked"]), (&json!(true), &json!([])), "{settled}");
    p["contact_tolerance"] = json!(0.001);
    let limit = pose_counts::NoReplyGuard::after(answered);
    let r = run(&mut s, SWEEP, p.clone());
    drop(limit);
    let (pair, of) = (&r["pairs"][0], &r["unchecked"][0]);
    assert_eq!((&r["certain"], &pair["certain"], &pair["unchecked_steps"]), (&json!(false), &json!(false), &json!(1)), "{r}");
    assert_eq!((r["unchecked"].as_array().unwrap().len(), &of["a"], &of["b"]), (1, &json!("BB"), &json!("BA")), "{r}");
    assert!(pair["uncertain"].as_str().unwrap().contains("could not be measured"), "{r}");
    assert_eq!(pair["too_close"], settled["pairs"][0]["too_close"], "{r}");
    // The middle of the stretch of 0.1 mm that was left.
    assert!((pair["first_contact"].as_f64().unwrap() - 10.0).abs() <= 0.1, "{r}");
    let r = run(&mut s, SWEEP, p);
    assert_eq!((&r["certain"], &r["unchecked"], &r["pairs"][0]["unchecked_steps"]), (&json!(true), &json!([]), &json!(0)), "{r}");
    assert!((r["pairs"][0]["first_contact"].as_f64().unwrap() - 10.0).abs() <= 0.001, "{r}");
}

/// The cube of edge `size` with its least corner at `lo`, as a body of its triangles; the corner is
/// the first one of the first triangle. `sides` of its six sides are there, the last one the top.
fn mesh_sides(lo: [f64; 3], size: f64, sides: usize) -> solidcraft_kernel::Body {
    // Corner `i` is on the far side in x, y and z where bit 0, 1 and 2 of it is set.
    let side = |i: u32, bit: u32| if i & bit == 0 { 0.0 } else { size };
    let corners: Vec<Vec3> = (0..8).map(|i| Vec3::new(lo[0] + side(i, 1), lo[1] + side(i, 2), lo[2] + side(i, 4))).collect();
    #[rustfmt::skip]
    let triangles = [
        [0, 2, 3], [0, 3, 1], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3],
        [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5], [4, 5, 7], [4, 7, 6],
    ];
    solidcraft_kernel::mesh_body(&corners, &triangles[..2 * sides]).unwrap()
}

/// [`mesh_sides`] with all six.
fn mesh_cube(lo: [f64; 3], size: f64) -> solidcraft_kernel::Body {
    mesh_sides(lo, size, 6)
}

/// `Block`, a cube of 10 mm with a hole of 4 by 4 mm through it (x and y 3 to 7), known to 0.01 mm
/// only, as a body read from a file may be.
fn loose_frame() -> solidcraft_doc::ModelBody {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [3, 3, 0], "operation": "cut", "targets": ["Block"]}));
    let mut frame = s.world_state().unwrap().body("Block").unwrap().clone();
    let mut record = frame.body.try_record().unwrap().clone();
    record.tolerance = 0.01;
    record.edges.iter_mut().for_each(|e| e.tolerance = 0.01);
    record.vertices.iter_mut().for_each(|v| v.tolerance = 0.01);
    frame.body = solidcraft_kernel::Body::from_record(record).unwrap();
    frame
}

/// A corner within the tolerance of a body's faces does not tell the side a mesh is on. A mesh cube
/// of 2 mm that starts 0.005 mm behind the wall x = 0 of a body known to 0.01 mm is inside it, as
/// its other corners show; one that starts 0.005 mm past the wall x = 3, in the hole, is 0.005 mm
/// away. One of 0.004 mm that starts 0.003 behind the wall has every corner within 0.01 of it: not
/// told.
#[test]
fn a_mesh_that_starts_at_a_loose_face_is_told_by_its_other_corners() {
    use solidcraft_kernel::PointClass::OnBoundary;
    let frame = loose_frame();
    let seen = |lo: [f64; 3], size: f64| {
        let first = frame.body.classify_point(Vec3::new(lo[0], lo[1], lo[2])).unwrap();
        assert_eq!(first, OnBoundary, "{lo:?}");
        let mut mesh = frame.clone();
        (mesh.name, mesh.body) = ("Scan".into(), mesh_cube(lo, size));
        [between::seen_on_triangles(&frame, &mesh, 0.1, None), between::seen_on_triangles(&mesh, &frame, 0.1, None)]
    };
    for inside in seen([0.005, 4.0, 4.0], 2.0) {
        assert!(matches!(inside, Seen::MeshOverlap { .. }));
    }
    for beside in seen([3.005, 4.0, 4.0], 2.0) {
        assert!(matches!(beside, Seen::Gap(g) if (g.distance - 0.005).abs() < 1e-9));
    }
    for near in seen([0.003, 5.0, 5.0], 0.004) {
        assert!(matches!(near, Seen::Unchecked));
    }
}

/// A part near a body's triangles may have a corner between them and the face they stand for: here
/// the first one, in the hole, with the rest of the part in the material. It is not outside for
/// that corner, unless it is farther from the triangles than they stand off the faces.
#[test]
fn a_part_near_the_triangles_is_not_told_by_one_corner_outside() {
    use cad_geom::triangle_parts::TrianglePart;
    let frame = loose_frame();
    let (void, stock) = (Vec3::new(3.1, 5.0, 5.0), Vec3::new(1.0, 5.0, 5.0));
    let part = |corners: [Vec3; 7]| TrianglePart { bounds: Aabb3 { min: stock, max: void }, corners };
    let through = part([void, stock, void, void, void, void, void]);
    let beside = part([void; 7]);
    let held = |parts: &[TrianglePart], far: bool, corners: usize| {
        let effort = between::Effort::new(10 * corners, || false);
        between::holds_part(&frame, parts.iter(), far, 10, effort)
    };
    assert_eq!([held(&[through], false, 7), held(&[through], true, 7)], [Some(true), Some(false)]);
    assert_eq!([held(&[beside], false, 7), held(&[beside], true, 7)], [Some(false), Some(false)]);
    // Fifty parts far off take a corner each. With fewer than that to ask, it is not told.
    assert_eq!([held(&[beside; 50], true, 50), held(&[beside; 50], true, 49)], [Some(false), None]);
}

/// A floor that looks up, from the origin 10 mm along x and y.
const FLOOR: [[f64; 3]; 3] = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];

/// A component with a mesh body, the scan of [`FLOOR`].
fn insert_floor(s: &mut Session, tag: &str) {
    let dir = std::env::temp_dir().join(format!("solidcraft-sweep-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("floor.stl");
    let corners: String = FLOOR.iter().map(|[x, y, z]| format!("vertex {x} {y} {z}\n")).collect();
    std::fs::write(&path, format!("solid floor\nfacet normal 0 0 1\nouter loop\n{corners}endloop\nendfacet\nendsolid floor\n")).unwrap();
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": "Scan"}));
    run(s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).count(), 1);
}

/// The triangle of `corners` `n` times, each `apart` from the one before.
fn sheets(corners: [[f64; 3]; 3], n: u32, apart: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let of = |i: u32| corners.map(|[x, y, z]| Vec3::new(x, y, z) + apart * f64::from(i));
    ((0..n).flat_map(of).collect(), (0..n).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect())
}

fn triangle_set((positions, triangles): (Vec<Vec3>, Vec<[u32; 3]>)) -> solidcraft_geom::mesh_distance::TriangleSet {
    solidcraft_geom::mesh_distance::TriangleSet::new(&solidcraft_geom::Mesh { positions, triangles, ..Default::default() })
}

/// Two sheets of 10 000 triangles, each through all of the other's, make 100 million crossings. A
/// limited number of the pairs is looked at, and the longest eight crossings are kept. The floors
/// lie at z = 0, the walls stand on x = 2 from z = -3 to 3 and cut each floor from y = 1 to
/// 3: 2 mm. All in one place they are one leaf of their set; 0.0000001 mm apart they are many.
#[test]
fn many_triangles_through_each_other_are_looked_at_in_part() {
    for apart in [0.0, 1e-7] {
        let floors = triangle_set(sheets(FLOOR, 10_000, Vec3::Z * apart));
        let walls = triangle_set(sheets([[2.0, 1.0, -3.0], [2.0, 5.0, -3.0], [2.0, 1.0, 3.0]], 10_000, Vec3::X * apart));
        let found = |looks: usize| {
            let mut looked = 0;
            let crossings = between::longest_crossings(&floors, &walls, || {
                looked += 1;
                looked > looks
            });
            assert!(crossings.windows(2).all(|two| two[0].length >= two[1].length));
            assert!(crossings.iter().all(|c| (c.length - 2.0).abs() < 0.01), "{crossings:?}");
            (looked, crossings.len())
        };
        // Told to end at the first look or the second, it has those of the pairs before.
        assert_eq!((found(0), found(1)), ((1, 8), (2, 8)));
        // Never told, it ends by itself after a million pairs, with a look between each 4096.
        assert_eq!(found(usize::MAX), (between::TRIANGLE_PAIRS_TRIED / between::PAIRS_BETWEEN_LOOKS - 1, 8));
    }
}

/// Two sheets of 100 triangles, all of one 5 mm over all of the other: 10 000 pairs, none nearer
/// than another, and every one is looked at. With one pair fewer to look at, or told to end before
/// the last, there is no distance.
#[test]
fn many_triangles_as_near_as_each_other_are_measured_to_the_end_or_not_at_all() {
    let above = FLOOR.map(|[x, y, z]| [x, y, z + 5.0]);
    for apart in [0.0, 1e-7] {
        let [a, b] = [FLOOR, above].map(|corners| triangle_set(sheets(corners, 100, Vec3::X * apart)));
        let measured = |most: usize, looks: usize| {
            let mut looked = 0;
            let effort = between::Effort::new(most, || {
                looked += 1;
                looked > looks
            });
            between::closest_triangles(&a, &b, effort).map(|d| d.distance)
        };
        assert_eq!([10_000, 9_999].map(|most| measured(most, usize::MAX)), [Some(5.0), None]);
        // A look between each 4096 pairs: two.
        assert_eq!([2, 1, 0].map(|looks| measured(10_000, looks)), [Some(5.0), None, None]);
    }
}

/// A pair of meshes whose search is broken off is not measured, whether the time is over or the
/// call is cancelled before there is a time: it has no distance.
#[test]
fn a_search_for_the_nearest_triangles_broken_off_is_no_distance() {
    struct Stopped;
    impl solidcraft_kernel::watch::Watch for Stopped {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let mut s = Session::default();
    block(&mut s, "Scans", "Block", 0.0);
    let block = s.world_state().unwrap().body("Block").unwrap().clone();
    let scan = |name: &str, z: f64| {
        let mut b = block.clone();
        let (corners, triangles) = sheets(FLOOR.map(|[x, y, _]| [x, y, z]), 100, Vec3::X * 0.01);
        (b.name, b.body) = (name.into(), solidcraft_kernel::mesh_body(&corners, &triangles).unwrap());
        b
    };
    let (a, b) = (scan("A", 0.0), scan("B", 5.0));
    let seen = |deadline| between::seen_on_triangles(&a, &b, 0.1, deadline);
    assert!(matches!(seen(None), Seen::Gap(g) if g.distance == 5.0));
    assert!(matches!(seen(Some(web_time::Instant::now())), Seen::Unchecked));
    let stopped = solidcraft_kernel::watch::watching(Arc::new(Stopped), || seen(None));
    assert!(matches!(stopped, Seen::Unchecked));
}

/// The bodies a sweep takes in are counted with its meshes where it measures them, and its pairs
/// are counted while they are gathered, those declared intended by themselves.
#[test]
fn a_sweep_counts_its_meshes_and_stops_at_its_most_pairs() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    insert_floor(&mut s, "count");
    // Three solids, and the mesh.
    let sampled = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 60, "step": 30, "against": ["BA", "BC"]});
    let mut followed = sampled.clone();
    followed["gap_tolerance"] = json!(0.1);
    let limit = pose_counts::SizeLimitGuard::set(Some(3), None);
    run(&mut s, SWEEP, sampled.clone());
    let refused = s.execute(SWEEP, &followed).unwrap_err().to_string();
    assert!(refused.contains("at most 3 bodies"), "{refused}");
    drop(limit);
    let limit = pose_counts::SizeLimitGuard::set(Some(4), Some(1));
    run(&mut s, SWEEP, sampled);
    let refused = s.execute(SWEEP, &followed).unwrap_err().to_string();
    assert!(refused.contains("more than 1 pairs to test"), "{refused}");
    run(&mut s, "assembly.intended_contact.add", json!({"a": "BB", "b": "BC", "reason": "a stop"}));
    let r = run(&mut s, SWEEP, followed.clone());
    assert_eq!((r["pairs"].as_array().unwrap().len(), r["intended"].as_array().unwrap().len()), (1, 1), "{r}");
    run(&mut s, "assembly.intended_contact.add", json!({"a": "BB", "b": "BA", "reason": "a stop"}));
    let refused = s.execute(SWEEP, &followed).unwrap_err().to_string();
    assert!(refused.contains("more than 1 pairs declared intended"), "{refused}");
    drop(limit);
    let r = run(&mut s, SWEEP, followed);
    assert_eq!((r["pairs"].as_array().unwrap().len(), r["intended"].as_array().unwrap().len()), (0, 2), "{r}");
}

/// `BB` slides 30 mm through `BA`: the two meet after the 10 mm between them. With no time left at the start
/// not one measurement is made, and the pair is open all the way instead of clear.
#[test]
fn a_sweep_out_of_time_measures_nothing_and_clears_nothing() {
    let s = three_blocks();
    let occurrence = occurrence(&s, "B");
    let tried = |until: web_time::Instant| {
        let sweep = Sweep {
            cmd: SWEEP,
            motion: Motion::Slide { occurrence, direction: Vec3::new(-1.0, 0.0, 0.0) },
            positions: vec![0.0, 30.0],
            step: 30.0,
            threshold: 0.0,
            contact_tolerance: None,
            unfollowed: false,
            cache: Arc::new(Mutex::new(PairCache::keeping_sets())),
            scene: Scene::of(&s, SWEEP, true).unwrap(),
            whole: Vec::new(),
            moving: vec!["BB".to_string()],
            candidates: vec!["BA".to_string()],
            ignore: Ignore::default(),
            excluded: Ignore::default(),
            until: Some(until),
        };
        between::tried(&s, &sweep, 0.01).unwrap()
    };
    let now = web_time::Instant::now();
    let out = tried(now);
    let gaps = out.gaps.unwrap();
    assert_eq!((out.measurements, gaps.pairs.len(), gaps.unchecked.len()), (0, 1, 0));
    let pair = &gaps.pairs[0];
    assert_eq!((pair.passage.blocked, pair.passage.open.as_slice()), (None, [[0.0, 30.0]].as_slice()));
    assert!(pair.uncertain.is_some_and(|why| why.contains("time ran out")), "{:?}", pair.uncertain);
    let out = tried(now + std::time::Duration::from_secs(600));
    let gaps = out.gaps.unwrap();
    let [clear_to, at] = gaps.pairs[0].passage.blocked.unwrap();
    assert!(out.measurements > 0 && clear_to <= at && (at - 10.0).abs() < 0.02, "{clear_to} {at}");
}

/// A leg of a route that cannot be worked out, here for want of pairs, is told with its reason, and the
/// others are played all the same: the route is not free, and the call is not refused.
#[test]
fn a_leg_that_cannot_be_worked_out_is_told_and_the_others_are_played() {
    let mut s = three_blocks();
    // Up to 5 mm before `BA`, on through `BC`'s place, and up from there.
    let call = json!({"occurrences": ["B"], "route": [{"move": [-5, 0, 0]}, {"move": [0, 0, 50]}, {"move": [0, 0, 5]}], "clearance": 1});
    let whole = run(&mut s, "inspect.removal_path", call.clone());
    assert_eq!(whole["result"], "free", "{whole}");
    let limit = pose_counts::SizeLimitGuard::set(None, Some(0));
    let r = run(&mut s, "inspect.removal_path", call);
    drop(limit);
    assert_eq!((&r["result"], r["legs"].as_array().unwrap().len()), (&json!("undecided"), 3), "{r}");
    let open = r["unsettled"].as_array().unwrap();
    assert!(!open.is_empty(), "{r}");
    for stretch in open {
        let reason = stretch["reason"].as_str().unwrap();
        assert!(
            reason.contains("could not be worked out: more than 0 pairs to test") && !reason.contains("bodies`") && !reason.contains("step"),
            "{r}"
        );
    }
}

/// Nothing comes nearer than `at_least`, and that is of every pair, one too that no gap could be measured
/// of. The cube `Head` starts 10 mm beside `Post` and goes over the scan of a floor, 5 mm above it. Its way
/// is free, as the boxes show, also where there is no room for the floor's triangles. The 10 mm are then the
/// least gap measured, but not known to be the least there is. The same where the two go side by side and
/// only `Post` has the floor to look out for, which it passes 10 mm beside and 5 mm above.
#[test]
fn the_least_room_counts_a_pair_that_could_not_be_measured() {
    let mut s = Session::default();
    insert_floor(&mut s, "least");
    let floor = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
    for (component, x, y) in [("Head", 20, 0), ("Post", 20, 20)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": component}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, y, 5], "body_name": component}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    let route = json!([{"move": [-40, 0, 0]}]);
    let mover = |name: &str| json!({"name": name, "occurrences": [name], "route": route, "durations": [1]});
    let calls = [
        ("inspect.removal_path", 5.0, json!({"occurrences": ["Head"], "route": route})),
        ("inspect.find_removal_path", 5.0, json!({"occurrences": ["Head"], "legs": route, "out": [-1, 0, 0]})),
        ("inspect.motion_timing", 5.0, json!({"movers": [mover("Head")]})),
        ("inspect.motion_timing", 10.0, json!({"movers": [mover("Head"), mover("Post")], "exclude_pairs": [["Head", floor]]})),
    ];
    let mut least = |id: &str, p: &Value| {
        let r = run(&mut s, id, p.clone());
        let of = if id == "inspect.motion_timing" { &r["schedules"][0] } else { &r };
        assert!(of["result"] == "free" || of["result"] == "found", "{r}");
        ["distance", "at_least"].map(|key| of["min_clearance"][key].as_f64().unwrap())
    };
    for (id, gap, p) in &calls {
        let [distance, at_least] = least(id, p);
        assert!((distance - gap).abs() < 1e-6 && (gap - 0.02..=distance).contains(&at_least), "{id} {p}: {distance} {at_least}");
        let limits = pose_counts::MeshLimitGuard::set(Some((0, 0)), None);
        let [distance, at_least] = least(id, p);
        drop(limits);
        assert!((distance - 10.0).abs() < 1e-6, "{id} {p}: {distance}");
        assert_eq!(at_least, 0.0, "{id} {p}");
    }
}

/// Three cubes (z 5 to 15) slide over the scan of a floor (z 0) and pass 5 mm above it. With no room for
/// more than the triangles of the pair at hand, the others are let go and made again, and the answer is
/// the same. A pair whose own triangles there is no room for, by one byte, is not measured, and neither
/// is one for which there is no time at the positions named: it is told, and the sweep is not certain.
#[test]
fn a_sweep_over_a_mesh_stays_within_its_memory_and_time() {
    let mut s = Session::default();
    insert_floor(&mut s, "room");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Head"}));
    for x in [20, 35, 50] {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 5], "body_name": format!("H{x}")}));
    }
    let p = json!({"occurrence": occurrence(&s, "Head"), "direction": [-1, 0, 0], "from": 0, "to": 60, "step": 30, "gap_tolerance": 0.1});
    let mut sweep = |room, time| {
        let _limits = pose_counts::MeshLimitGuard::set(room, time);
        pose_counts::take_mesh_bytes();
        let mut r = run(&mut s, SWEEP, p.clone());
        r.as_object_mut().unwrap().remove("elapsed_ms");
        (r, pose_counts::take_mesh_bytes())
    };
    let (whole, (kept, pair)) = sweep(None, None);
    assert_eq!((whole["pairs"].as_array().unwrap().len(), &whole["certain"]), (3, &json!(true)), "{whole}");
    assert!(
        whole["pairs"].as_array().unwrap().iter().all(|p| (p["min_clearance"].as_f64().unwrap() - 5.0).abs() < 1e-9 && p["exact"] == false),
        "{whole}"
    );
    let (same, (least, _)) = sweep(Some((0, usize::MAX)), None);
    assert_eq!(same, whole);
    assert!(least == pair && pair < kept, "{least} {pair} {kept}");
    for (room, time) in [(Some((usize::MAX, pair - 1)), None), (None, Some(std::time::Duration::ZERO))] {
        let (r, _) = sweep(room, time);
        assert_eq!((&r["certain"], &r["pairs_tested"], r["unchecked"].as_array().unwrap().len()), (&json!(false), &json!(3), 3), "{r}");
        assert!(r["pairs"].as_array().unwrap().iter().all(|p| p["min_clearance"].is_null() && p["unchecked_steps"] == 3), "{r}");
    }
}

/// A scan of 1000 loose triangles, half of them 2 mm past the side x = 10 of a cube and half as far past
/// y = 10: its box meets the cube's, so its connected parts are asked for. Each triangle is one, of 6 +
/// 7 * 3 = 27 numbers, and takes 8 bytes more while they are told apart: 224 bytes. The cube is one part.
/// The pair is measured where there is that much room beside the triangles of both, and with less it is
/// not, and never takes more than there is.
#[test]
fn loose_triangles_are_told_apart_in_the_room_of_their_pair() {
    let mut s = Session::default();
    block(&mut s, "Fixture", "Block", 0.0);
    let block = s.world_state().unwrap().body("Block").unwrap().clone();
    let (mut corners, first) = sheets([[12.0, 5.0, 1.0], [12.0, 6.0, 1.0], [12.0, 5.0, 1.005]], 500, Vec3::Z * 0.01);
    corners.extend(sheets([[5.0, 12.0, 1.0], [6.0, 12.0, 1.0], [5.0, 12.0, 1.005]], 500, Vec3::Z * 0.01).0);
    let triangles: Vec<[u32; 3]> = first.iter().copied().chain(first.iter().map(|t| t.map(|corner| corner + 1500))).collect();
    let mut scan = block.clone();
    (scan.name, scan.body) = ("Scan".into(), solidcraft_kernel::mesh_body(&corners, &triangles).unwrap());
    let measured = |room: usize| {
        let _limits = pose_counts::MeshLimitGuard::set(Some((usize::MAX, room)), None);
        pose_counts::take_mesh_bytes();
        let seen = between::seen_on_triangles(&block, &scan, 0.1, None);
        (seen, pose_counts::take_mesh_bytes().1)
    };
    let (seen, whole) = measured(usize::MAX);
    assert!(matches!(seen, Seen::Gap(g) if (g.distance - 2.0).abs() < 1e-9));
    let sets = whole - 1001 * 216;
    for room in [sets, sets + 1000 * 224 - 1] {
        let (seen, taken) = measured(room);
        assert!(matches!(seen, Seen::Unchecked) && taken == sets, "{room}: {taken}");
    }
    let (seen, taken) = measured(sets + 1000 * 224);
    assert!(matches!(seen, Seen::Gap(g) if (g.distance - 2.0).abs() < 1e-9) && taken == whole, "{taken} {whole}");
}

/// How much two scans of 1000 triangles, 5 mm apart, take is told by how many they are: with a byte less
/// than that they are not measured and no memory is taken for either, though each alone would fit. With
/// just that much they are. A solid's twelve triangles are counted once it is meshed: with a byte less
/// than they take, only the one of the scan beside it is taken in. A scan gives the same ones in the same
/// order whether read where they are or copied to be shown.
#[test]
fn a_mesh_too_large_for_its_pair_is_told_by_its_number_of_triangles() {
    use solidcraft_geom::mesh_distance::TriangleSet;
    let mut s = Session::default();
    block(&mut s, "Fixture", "Block", 0.0);
    let block = s.world_state().unwrap().body("Block").unwrap().clone();
    let scan = |name: &str, z: f64, n: u32| {
        let mut b = block.clone();
        let (corners, triangles) = sheets(FLOOR.map(|[x, y, _]| [x, y, z]), n, Vec3::X * 0.01);
        (b.name, b.body) = (name.into(), solidcraft_kernel::mesh_body(&corners, &triangles).unwrap());
        b
    };
    let measured = |a: &solidcraft_doc::ModelBody, b: &solidcraft_doc::ModelBody, room: usize| {
        let _limits = pose_counts::MeshLimitGuard::set(Some((usize::MAX, room)), None);
        pose_counts::take_mesh_bytes();
        pose_counts::take_triangles();
        let seen = between::seen_on_triangles(a, b, 0.1, None);
        let gap = if let Seen::Gap(g) = seen { Some(g.distance) } else { None };
        assert_eq!(gap.is_none(), matches!(seen, Seen::Unchecked));
        (gap, pose_counts::take_triangles(), pose_counts::take_mesh_bytes().1)
    };
    let (low, high) = (scan("Low", -5.0, 1000), scan("High", 0.0, 1000));
    let both = 2 * TriangleSet::bytes_for(1000);
    assert_eq!(measured(&low, &high, both - 1), (None, 0, 0));
    assert_eq!(measured(&low, &high, both), (Some(5.0), 2000, both));

    let (one, twelve) = (TriangleSet::bytes_for(1), TriangleSet::bytes_for(12));
    let under = scan("Under", -5.0, 1);
    assert_eq!(measured(&block, &under, twelve - 1), (None, 1, 0));
    assert_eq!(measured(&block, &under, one + twelve), (Some(5.0), 13, one + twelve));

    let cube = mesh_cube([0.0; 3], 10.0);
    let (corners, triangles) = cube.triangle_mesh().unwrap();
    let read = TriangleSet::try_from_indexed(corners, triangles, &[], None).unwrap();
    let copied = TriangleSet::new(&cube.mesh(&solidcraft_kernel::MeshTolerance::chord(1.0)).unwrap());
    assert!((0..13).all(|t| read.triangle(t) == copied.triangle(t)) && read.len() == 12 && read.triangle(11).is_some());
}

/// `Block` (x 20 to 30, y 0 to 10) slides 19.5 mm along -x, 2 mm beside a rail. The design mirrors it
/// and the rail in x = 0, so its image (x -30 to -20) comes to meet it: 1 mm is left between them at
/// the end. A part placed twice leaves the image to the design itself, whose frame stands still. One
/// placed once takes it along in its own, and it goes over the stop (x -10 to -8) all the same. Where
/// the image is between two positions is not known, and it is held against every body: with no room
/// for those pairs the sweep is not refused, and says that they are missing. The rail's image is made
/// anew with it each time and comes out as it was: it stands.
#[test]
fn a_body_whose_shape_follows_the_sweep_is_not_taken_to_stand() {
    for twice in [true, false] {
        let mut s = Session::default();
        block(&mut s, "Carriage", "Block", 20.0);
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": "Frame"}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": 10, "corner": [-60, 12, 0], "body_name": "Rail"}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 10, "height": 10, "corner": [-10, 0, 0], "body_name": "Stop"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let carriage = occurrence(&s, "Carriage");
        if twice {
            let component = s.doc.occurrences.iter().find(|o| o.id == carriage).unwrap().component;
            run(&mut s, "occurrence.copy", json!({"component": component, "translate": [0, 200, 0]}));
        }
        let mirrored = run(&mut s, "solid.mirror", json!({"bodies": ["Block", "Rail"], "plane": "YZ"}));
        let [image, rail_image] = [0, 1].map(|i| mirrored["created_bodies"][i].as_str().unwrap().to_string());
        let p = json!({"occurrence": carriage, "direction": [-1, 0, 0], "from": 0, "to": 19.5, "step": 19.5, "gap_tolerance": 0.1});
        let r = run(&mut s, SWEEP, p.clone());
        let pair = |a: &str, b: &str| r["pairs"].as_array().unwrap().iter().find(|p| p["a"] == a && p["b"] == b).unwrap_or(&Value::Null);
        let (met, least) = if twice { (pair("Block", &image), 1.0) } else { (pair(&image, "Stop"), 0.0) };
        assert!(met["min_clearance"].as_f64().is_some_and(|d| (d - least).abs() < 1e-6), "twice {twice}: {r}");
        assert_eq!((&met["at"], &met["certain"], &r["certain"]), (&json!(19.5), &json!(false), &json!(false)), "twice {twice}: {r}");
        for rail in ["Rail", &rail_image] {
            let beside = pair("Block", rail);
            assert!(beside["min_clearance"].as_f64().is_some_and(|d| (d - 2.0).abs() < 1e-6), "twice {twice}, {rail}: {r}");
            assert_eq!(beside["certain"], true, "twice {twice}, {rail}: {r}");
        }
        let _limit = pose_counts::SizeLimitGuard::set(None, Some(2));
        let r = run(&mut s, SWEEP, p);
        assert_eq!((&r["pairs_tested"], &r["certain"]), (&json!(2), &json!(false)), "twice {twice}: {r}");
        assert!(r["pairs"].as_array().unwrap().iter().all(|p| p["a"] == "Block" && p["certain"] == true), "twice {twice}: {r}");
        assert!(r["sampling"].as_str().unwrap().ends_with("some were left out."), "twice {twice}: {r}");
    }
}

/// A body that another copy of the design makes again is in the same shape where it comes out the same:
/// a solid by its faces, a mesh body by its triangles.
#[test]
fn a_body_made_again_is_told_by_what_it_is_made_of() {
    use between::same_geometry;
    let solid = |x: f64| {
        let mut s = Session::default();
        block(&mut s, "Part", "Block", x);
        s.world_state().unwrap().body("Block").unwrap().body.clone()
    };
    assert!(same_geometry(&solid(0.0), &solid(0.0)) && !same_geometry(&solid(0.0), &solid(1.0)));
    let (mesh, again) = (mesh_cube([0.0; 3], 10.0), mesh_cube([0.0; 3], 10.0));
    assert!(!mesh.same_shape(&again) && same_geometry(&mesh, &again));
    // Their triangles are read where they are: it takes no room.
    let limits = pose_counts::MeshLimitGuard::set(Some((0, 0)), None);
    assert!(same_geometry(&mesh, &again));
    drop(limits);
    for other in [mesh_cube([1.0, 0.0, 0.0], 10.0), mesh_sides([0.0; 3], 10.0, 5), solid(0.0)] {
        assert!(!same_geometry(&mesh, &other) && !same_geometry(&other, &mesh));
    }
}

/// The bar, turned level (y -√2 to √2), slides along beside `BA` (from y = 5): 5 - √2 mm apart all the
/// way. The box its part's turns into holds more, and meets `BA`'s; the exact one, taken for the pairs
/// that are left, does not. When the pair cannot be measured, neither box leaves it out, nor is it one
/// too many for the limit. That comes first: once it is measured, the exact box is the one known.
#[test]
fn a_nearest_pair_that_cannot_be_measured_is_not_left_out() {
    let mut s = tilted_bar_session(true);
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 10, "step": 5, "against": ["BA"], "gap_tolerance": 0.1});
    let guards = (pose_counts::SizeLimitGuard::set(None, Some(0)), pose_counts::NoReplyGuard::after(0));
    let r = run(&mut s, SWEEP, p.clone());
    drop(guards);
    assert_eq!((&r["certain"], &r["pairs_tested"], &r["pairs_culled"]), (&json!(false), &json!(1), &json!(0)), "{r}");
    let (pair, of) = (&r["pairs"][0], &r["unchecked"][0]);
    assert_eq!((&pair["min_clearance"], &pair["certain"], &pair["unchecked_steps"]), (&Value::Null, &json!(false), &json!(3)), "{r}");
    assert_eq!((&of["a"], &of["b"]), (&json!("Bar"), &json!("BA")), "{r}");
    let r = run(&mut s, SWEEP, p);
    assert!((r["pairs"][0]["min_clearance"].as_f64().unwrap() - (5.0 - 2f64.sqrt())).abs() < 1e-6, "{r}");
    assert_eq!((&r["certain"], &r["pairs_tested"], &r["pairs_culled"]), (&json!(true), &json!(1), &json!(0)), "{r}");
}

/// Seventeen posts of 1 mm stand in a row, each 1 mm farther from the block than the one before. When
/// none of the nearest sixteen can be measured, the last may still be the nearest of all: it is left
/// out by its box, and the reply says so.
#[test]
fn pairs_left_out_without_a_gap_to_hold_them_against_are_told() {
    let mut s = Session::default();
    block(&mut s, "Slide", "Block", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Posts"}));
    for i in 1..=17 {
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [2 * i, 10 + i, 0], "body_name": format!("P{i}")}));
    }
    let o = occurrence(&s, "Slide");
    let p = json!({"occurrence": o, "direction": [1, 0, 0], "from": 0, "to": 40, "step": 20, "gap_tolerance": 0.1});
    let told = |r: &Value| r["sampling"].as_str().unwrap().contains("may be nearer than every gap measured");
    let r = run(&mut s, SWEEP, p.clone());
    assert_eq!((&r["certain"], &r["pairs_tested"], &r["pairs_culled"], told(&r)), (&json!(true), &json!(1), &json!(16), false), "{r}");
    let _silent = pose_counts::NoReplyGuard::after(0);
    let r = run(&mut s, SWEEP, p);
    assert_eq!((&r["certain"], &r["pairs_tested"], &r["pairs_culled"], told(&r)), (&json!(false), &json!(16), &json!(1), true), "{r}");
    assert_eq!(r["unchecked"].as_array().unwrap().len(), 16, "{r}");
}

/// Two mesh cubes of 10 mm, one 5 mm along x, y and z from the other, overlap for sure: a point
/// inside both is found where their triangles cross. With the time over before it is looked for,
/// that they meet is all that is known. Without its top the second has no inside to look in.
#[test]
fn meshes_that_meet_overlap_for_sure_only_where_a_shared_point_is_found() {
    let mut s = Session::default();
    block(&mut s, "Scans", "Block", 0.0);
    let block = s.world_state().unwrap().body("Block").unwrap().clone();
    let named = |name: &str, body: solidcraft_kernel::Body| {
        let mut b = block.clone();
        (b.name, b.body) = (name.into(), body);
        b
    };
    let (a, b) = (named("A", mesh_cube([0.0; 3], 10.0)), named("B", mesh_cube([5.0; 3], 10.0)));
    let sure = |b: &solidcraft_doc::ModelBody, deadline| match between::seen_on_triangles(&a, b, 0.1, deadline) {
        Seen::MeshOverlap { sure, .. } => Some(sure),
        _ => None,
    };
    assert_eq!(sure(&b, None), Some(true));
    assert_eq!(sure(&b, Some(web_time::Instant::now())), Some(false));
    let open = named("Open", mesh_sides([5.0; 3], 10.0, 5));
    assert_eq!(sure(&open, None), Some(false));
}

/// Triangles asked for 0.01 mm stand that far off the faces at most where the mesher reports no face
/// or edge past it. Of one past it the report tells only how far it is off in a few places, so it is
/// not known, and the body is not measured.
#[test]
fn triangles_stand_off_the_faces_by_what_the_mesher_reports() {
    use solidcraft_kernel::api::mesh_export::{Cap, CappedEdge, EdgeCap, OverTolerance, RefusedFace};
    let of = |report: solidcraft_kernel::PlanStats| between::stands_off(&report, 0.01);
    let whole = solidcraft_kernel::PlanStats { planar: 6, ..Default::default() };
    assert_eq!(of(whole.clone()), Some(0.01));
    let face = |sag: f64, unmeasured: usize| OverTolerance { face: 1, sag, unmeasured, tol: 0.01, within: sag <= 0.01, caps: vec![Cap::Refine] };
    let faces = |list: &[OverTolerance]| solidcraft_kernel::PlanStats { over_tolerance: list.to_vec(), ..whole.clone() };
    assert_eq!(of(faces(&[face(0.04, 0), face(0.002, 0)])), None, "measured at the middles of its triangles and their sides only");
    assert_eq!(of(faces(&[face(0.002, 0)])), Some(0.01));
    assert_eq!(of(faces(&[face(0.002, 3)])), None, "three places have no point of the surface");
    assert_eq!(of(faces(&[face(f64::NAN, 0)])), None);
    // An edge's chords are measured in a few places: within the tolerance they are as any edge's,
    // past it they may lie farther off in between.
    let edge = |sag: f64| CappedEdge { edge: 2, cap: EdgeCap::Nodes, sag, excess: 4.0, tol: 0.01, within: sag <= 0.01 };
    let edges = |sag: f64| solidcraft_kernel::PlanStats { edges_capped: vec![edge(sag)], ..whole.clone() };
    assert_eq!(of(edges(0.004)), Some(0.01));
    assert_eq!(of(edges(0.04)), None);
    // A face left out, and one filled in off its surface.
    let refused = || vec![RefusedFace { face: 3, reason: "its loops cross".into() }];
    assert_eq!(of(solidcraft_kernel::PlanStats { unmeshed: refused(), ..whole.clone() }), None);
    assert_eq!(of(solidcraft_kernel::PlanStats { lenient: refused(), ..whole.clone() }), None);
}

/// Stopped at any point, a sweep followed between its positions is refused whole and leaves the
/// design as it was.
#[test]
fn a_cancelled_search_between_the_positions_changes_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct After(AtomicUsize);
    impl solidcraft_kernel::watch::Watch for After {
        fn cancelled(&self) -> bool {
            self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 40, "step": 20, "clearance": 1, "gap_tolerance": 0.01});
    let before = s.doc.to_json();
    for checks in [0, 1, 3, 10, 30] {
        let r = solidcraft_kernel::watch::watching(Arc::new(After(AtomicUsize::new(checks))), || s.execute(SWEEP, &p));
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "after {checks} checks: {r:?}");
        assert_eq!(before, s.doc.to_json(), "after {checks} checks");
    }
    assert_eq!(run(&mut s, SWEEP, p)["certain"], true);
    assert_eq!(before, s.doc.to_json());
}

/// A component with one 10 mm cube, `body` named, its corner at `x`.
fn block(s: &mut Session, component: &str, body: &str, x: f64) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": body}));
}

/// Cubes `BA` (x 0 to 10) and `BB` (x 20 to 30) in components A and B, `BC` (x -40 to -30) in C,
/// A grounded.
fn three_blocks() -> Session {
    let mut s = Session::default();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 20.0);
    block(&mut s, "C", "BC", -40.0);
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    s
}

/// The blocks, `BB` on a slider `Rail` to `BA`: at 0 their faces touch, at 10 `BB` is where
/// `three_blocks` has it, below 0 it goes into `BA`.
fn slider() -> Session {
    let mut s = three_blocks();
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    s
}

/// The blocks, `BB` turning on a revolute `Hinge` about the vertical line midway between it and
/// `BA`: half a turn takes it through `BA`.
fn hinge() -> Session {
    let mut s = three_blocks();
    let (a, b) = (occurrence(&s, "A"), occurrence(&s, "B"));
    let at = |o: u64| json!({"occurrence": o, "point": [15, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "name": "Hinge"}));
    s
}

type Outcome = std::result::Result<Value, String>;

/// What a call came to, its time and measurement count left out: the reply, or the error's message.
fn outcome(r: Result<Value>) -> (Outcome, u64) {
    match r {
        Ok(mut v) => {
            let m = v.get("measurements").and_then(Value::as_u64).unwrap_or(0);
            if let Some(o) = v.as_object_mut() {
                o.remove("elapsed_ms");
                o.remove("measurements");
                // What the reference does not say: the nearest points and the note on sampling.
                o.remove("sampling");
                for pair in o.get_mut("pairs").and_then(Value::as_array_mut).into_iter().flatten() {
                    if let Some(pair) = pair.as_object_mut() {
                        for k in ["from", "to"] {
                            pair.remove(k);
                        }
                    }
                }
            }
            (Ok(v), m)
        }
        Err(e) => (Err(e.to_string()), 0),
    }
}

/// An outcome as written: every number to the bit (`-0.0` apart from `0.0`).
fn written(o: &Outcome) -> String {
    match o {
        Ok(v) => format!("ok {v}"),
        Err(e) => format!("error {e}"),
    }
}

/// `f` on `s` and `p`, with the positions it posed and the pair measurements it made.
fn counted(s: &mut Session, p: &Value, f: fn(&mut Session, &Value) -> Result<Value>) -> (Outcome, usize, u64) {
    pose_counts::take();
    let (o, m) = outcome(f(s, p));
    (o, pose_counts::take(), m)
}

/// The reference and the command on `p`: the same outcome, to the bit (excluding `elapsed_ms`
/// and `measurements`), with no more measurements than the reference. Returns the outcome with
/// the positions each posed and the measurements each made (reference first).
fn parity_measurements(s: &mut Session, p: &Value, new_first: bool) -> (Outcome, usize, usize, u64, u64) {
    let ((old, before, before_m), (new, after, after_m)) = if new_first {
        let new = counted(s, p, super::sweep_clearance);
        (counted(s, p, old_sweep_clearance), new)
    } else {
        let old = counted(s, p, old_sweep_clearance);
        (old, counted(s, p, super::sweep_clearance))
    };
    assert_eq!(written(&new), written(&old), "{p}");
    assert!(after_m <= before_m, "measurements grew ({after_m} > {before_m}) for {p}: {new:?}");
    (new, before, after, before_m, after_m)
}

/// The reference and the command on `p`: the same outcome, to the bit. Returns it with the
/// positions each posed (reference first). `new_first` runs the command first: the copies of
/// both share the session's placed bodies.
fn parity(s: &mut Session, p: &Value, new_first: bool) -> (Outcome, usize, usize) {
    let (new, before, after, _, _) = parity_measurements(s, p, new_first);
    (new, before, after)
}

fn steps(o: &Outcome) -> usize {
    o.as_ref().ok().and_then(|v| v["steps"].as_u64()).and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

fn pairs_tested(o: &Outcome) -> u64 {
    o.as_ref().ok().and_then(|v| v["pairs_tested"].as_u64()).unwrap_or(0)
}

/// How many positions a sweep of an occurrence of `bodies` bodies keeps with their placed bodies.
fn placed_positions(bodies: usize) -> usize {
    MAX_KEPT_PLACEMENTS / bodies
}

/// The whole reply of the command on `p`, but for the time it took, with the positions it posed.
fn whole_reply(s: &mut Session, p: &Value) -> (Value, usize) {
    pose_counts::take();
    let mut reply = run(s, SWEEP, p.clone());
    let poses = pose_counts::take();
    assert!(reply.as_object_mut().unwrap().remove("elapsed_ms").is_some(), "{reply}");
    (reply, poses)
}

/// Every pair measured, by name, as a sorted list: overlap, gap (its bits) or unchecked.
fn seen_list(m: &HashMap<(String, String), Seen>) -> Vec<String> {
    let mut out: Vec<String> = m
        .iter()
        .map(|((a, b), seen)| match seen {
            Seen::Overlap => format!("{a} {b} overlap"),
            Seen::MeshOverlap { off, sure } => format!("{a} {b} mesh overlap {:x} {sure}", off.to_bits()),
            Seen::MaybeOverlap { off } => format!("{a} {b} maybe overlap {:x}", off.to_bits()),
            Seen::Gap(g) => format!("{a} {b} gap {:x}", g.distance.to_bits()),
            Seen::Unchecked => format!("{a} {b} unchecked"),
        })
        .collect();
    out.sort();
    out
}

fn box_bits(b: &Aabb3) -> [u64; 6] {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
}

/// What a posed copy places, to the bit: the occurrences, the joints' values and the values Capture
/// Position goes back to, the moves not captured yet and every body's world box.
fn copy_state(t: &Session) -> Vec<String> {
    let mut out = Vec::new();
    for o in &t.doc.occurrences {
        out.push(format!("occurrence {} {:?}", o.id, o.transform.map(|row| row.map(f64::to_bits))));
    }
    for j in &t.doc.assembly.joints {
        out.push(format!("joint {} {:?}", j.id, j.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()));
    }
    for (o, m) in &t.pending_moves {
        out.push(format!("move {o} {:?}", m.map(|row| row.map(f64::to_bits))));
    }
    out.push(format!("bases {:?}", t.pending_joint_bases));
    for b in &t.world_state().unwrap().bodies {
        out.push(format!("body {} {:?}", b.name, box_bits(&world_box(b))));
    }
    out
}

/// The premise of the change: a position posed again, after others, is the same copy, and
/// measures the same once its world was placed (as the box pass leaves the copies it keeps). So
/// does a copy kept without its placed bodies.
#[test]
fn posing_a_position_again_gives_the_same_copy() {
    let cases = [(slider(), "Rail", [10.0, -2.5, 3.0, -10.0, 0.0]), (hinge(), "Hinge", [0.0, 45.0, 180.0, 97.5, -30.0])];
    for (s, name, positions) in cases {
        let motion = Motion::Joint { id: joint(&s, name) };
        let cache: Arc<Mutex<PairCache>> = Arc::default();
        let pairs = [("BB".to_string(), "BA".to_string()), ("BB".to_string(), "BC".to_string())];
        let firsts: Vec<(Vec<String>, Vec<String>)> = positions
            .iter()
            .map(|&x| {
                let mut t = pose(&s, &motion, x, &cache).unwrap();
                let measured = seen_list(&measure(&mut t, &pairs).unwrap());
                (copy_state(&t), measured)
            })
            .collect();
        for (&x, (state, measured)) in positions.iter().zip(&firsts).rev() {
            let mut t = pose(&s, &motion, x, &cache).unwrap();
            assert_eq!(&copy_state(&t), state, "{name} at {x}");
            let mut aside = set_aside(&t, &s);
            assert!(Arc::ptr_eq(&aside.doc, &t.doc) && Arc::ptr_eq(&aside.model.state(), &t.model.state()), "{name} at {x}");
            assert!(!Arc::ptr_eq(&aside.world_state().unwrap(), &t.world_state().unwrap()), "{name} at {x}: placed again");
            assert_eq!(&copy_state(&aside), state, "{name} at {x}, set aside");
            assert_eq!(&seen_list(&measure(&mut t, &pairs).unwrap()), measured, "{name} at {x}");
            // Measured afresh, not from the pairs the others measured.
            aside.clearance_cache = Arc::default();
            assert_eq!(&seen_list(&measure(&mut aside, &pairs).unwrap()), measured, "{name} at {x}, set aside");
        }
    }
}

/// Without refinement a joint sweep poses each position once, where it posed it twice.
#[test]
fn a_joint_sweep_poses_each_position_once() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 1});
    let (o, before, after) = parity(&mut s, &p, false);
    assert_eq!(steps(&o), 21, "{o:?}");
    assert!(pairs_tested(&o) > 0, "{o:?}");
    assert_eq!(after, 21, "one pose per position: {o:?}");
    assert_eq!(before, 42, "the reference posed every position twice: {o:?}");
    // The command, run as one, is this one.
    pose_counts::take();
    let r = run(&mut s, SWEEP, p);
    assert_eq!(pose_counts::take(), 21, "{r}");
}

/// Refining the first contact poses only the midpoints again, as before.
#[test]
fn a_refined_joint_sweep_saves_one_pose_per_position() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5, "contact_tolerance": 0.25});
    let (o, before, after) = parity(&mut s, &p, true);
    assert_eq!(steps(&o), 5, "{o:?}");
    assert!(after > 5, "the midpoints are posed: {o:?}");
    assert_eq!(before - after, 5, "{o:?}");
}

/// Past the positions kept, the sweep poses them again: the copies held stay bounded.
#[test]
fn positions_past_the_kept_ones_are_posed_again() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 0.3});
    // One more than the positions kept with their placed bodies.
    let kept = placed_positions(1) + 1;
    let _guard = pose_counts::DesignLimitGuard::set(kept);
    let (o, before, after) = parity(&mut s, &p, false);
    let n = steps(&o);
    assert!(n > kept, "{n} positions");
    assert_eq!(after, n + (n - kept), "{o:?}");
    assert_eq!(before, 2 * n, "{o:?}");
}

/// Past the positions kept with their placed bodies (half as many for an occurrence of two), the
/// designs alone are kept: no position is posed again.
#[test]
fn positions_past_the_placed_ones_are_not_posed_again() {
    let mut s = Session::default();
    block(&mut s, "A", "BA", 0.0);
    block(&mut s, "B", "BB", 20.0);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 30, 0], "body_name": "BB2"}));
    let a = occurrence(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!(s.world_state().unwrap().bodies.iter().any(|b| b.name == "BB2"));
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 0.5});
    let (o, before, after) = parity(&mut s, &p, true);
    let n = steps(&o);
    assert!(n > placed_positions(2), "{n} positions");
    assert_eq!(after, n, "{o:?}");
    assert_eq!(before, 2 * n, "{o:?}");
}

/// A slide poses nothing for its boxes: it poses as it did.
#[test]
fn a_slide_poses_as_before() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    let p = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "contact_tolerance": 0.5});
    let (o, before, after) = parity(&mut s, &p, false);
    assert!(pairs_tested(&o) > 0, "{o:?}");
    assert_eq!(after, before, "{o:?}");
}

/// A `direction` sweep of an occurrence held by a joint is refused before boxes or position 0 are
/// measured (#32749): 1 trial pose instead of posing and measuring position 0 first.
#[test]
fn a_slide_on_a_joint_held_occurrence_refuses_before_measuring_position_zero() {
    let mut rigid = three_blocks();
    let (a, b_rigid) = (occurrence(&rigid, "A"), occurrence(&rigid, "B"));
    run(
        &mut rigid,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": a, "point": [10, 5, 5]}, "b": {"occurrence": b_rigid, "point": [20, 5, 5]}, "name": "Bolt"}),
    );
    let mut slid = slider();
    let b_slid = occurrence(&slid, "B");
    let mut turned = hinge();
    let b_turned = occurrence(&turned, "B");
    for (label, s, b, dir) in [
        ("rigid", &mut rigid, b_rigid, json!([-1, 0, 0])),
        ("slider", &mut slid, b_slid, json!([-1, 0, 0])),
        ("hinge", &mut turned, b_turned, json!([0, 0, 1])),
    ] {
        let p = json!({"occurrence": b, "direction": dir, "from": 0, "to": 50, "step": 10});
        let (o, before, after) = parity(s, &p, false);
        let err = o.as_ref().expect_err(label);
        assert!(err.contains("joints hold the occurrence in place"), "{label}: {err}");
        assert_eq!(after, 1, "{label}: refused on the single trial pose, before position 0");
        assert_eq!(before, 2, "{label}: reference posed position 0 and measured it before failing at step 1");
    }
    // Even with `against: []` (0 pairs to measure), refusal happens before boxes/culling.
    for from in [0, 10] {
        let p = json!({"occurrence": b_slid, "direction": [-1, 0, 0], "from": from, "to": 30, "step": 10, "against": []});
        let (o, count, _) = counted(&mut slid, &p, super::sweep_clearance);
        let err = o.expect_err("held occurrence must be refused even with empty against");
        assert!(err.contains("joints hold the occurrence in place"), "{err}");
        assert_eq!(count, 1, "from={from}: one trial pose");
    }
    // A sweep whose only position is 0 moves nothing and still succeeds.
    let p_zero = json!({"occurrence": b_slid, "direction": [-1, 0, 0], "from": 0, "to": 0, "step": 1});
    let (o, before, after) = parity(&mut slid, &p_zero, false);
    assert_eq!(steps(&o), 1, "{o:?}");
    assert_eq!(after, before, "{o:?}");
}

/// On a free occurrence, the trial pose is kept and reused for its position: bit-identical output
/// and no extra pose across different `from`/`to` ranges.
#[test]
fn a_free_slide_reuses_the_checked_pose_for_bit_identical_results() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    for (i, p) in [
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 5, "to": 30, "step": 5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": -10, "to": 20, "step": 10}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 0, "step": 1}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "contact_tolerance": 0.5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5, "ignore_after_contact": ["BA"]}),
    ]
    .iter()
    .enumerate()
    {
        let (o, before, after) = parity(&mut s, p, !i.is_multiple_of(2));
        assert!(o.is_ok(), "{p}: {o:?}");
        assert_eq!(after, before, "{p}: no extra pose");
    }
    // When `ignore_after_contact` freezes every pair at position 0, the kept trial copy is dropped
    // cleanly and the reply still matches the reference to the bit.
    let p_early = json!({"occurrence": b, "direction": [0, 1, 0], "from": 0, "to": 20, "step": 5, "clearance": 12, "ignore_after_contact": ["BA"]});
    let (o, _before, _after) = parity(&mut s, &p_early, false);
    assert!(o.is_ok(), "{o:?}");
}

/// A hinge turned through `BA` and back out.
#[test]
fn a_hinge_sweep_matches_the_reference() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    for (i, p) in [
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 180, "step": 30}),
        json!({"occurrence": b, "joint": "Hinge", "from": 180, "to": -90, "step": 22.5, "contact_tolerance": 1}),
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 360, "step": 45, "clearance": 2, "ignore_after_contact": ["BA"]}),
    ]
    .iter()
    .enumerate()
    {
        let (o, before, after) = parity(&mut s, p, !i.is_multiple_of(2));
        if pairs_tested(&o) > 0 {
            assert!(after < before, "{p}: {o:?}");
        }
    }
}

/// Edge cases: one position, nothing to test against, a pair dropped after its first contact
/// (the measurements stop early), a clearance exactly at the gap, a joint held at its limit (an
/// error in the box pass), and positions that do not fit in the world.
#[test]
fn edge_cases_match_the_reference() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let call = |extra: Value| {
        let mut p = json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5});
        if let (Some(fields), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            fields.extend(extra.clone());
        }
        p
    };
    // One position, `BB` in `BA`: the kept copy is measured.
    let (o, before, after) = parity(&mut s, &call(json!({"from": -5, "to": -5})), false);
    assert_eq!((steps(&o), before, after), (1, 2, 1), "{o:?}");
    // Nothing to test against: no measurement, so no pose saved.
    let (o, before, after) = parity(&mut s, &call(json!({"against": []})), true);
    if o.is_ok() {
        assert_eq!(pairs_tested(&o), 0, "{o:?}");
        assert_eq!((before, after), (5, 5), "{o:?}");
    }
    // Every pair dropped after its first contact: the measurements stop there.
    let (o, before, after) = parity(&mut s, &call(json!({"ignore_after_contact": ["BB"], "against": ["BA"]})), false);
    assert_eq!(after, 5, "{o:?}");
    assert!(before > after && before < 10, "the reference stopped early too: {o:?}");
    // A clearance of exactly the gap at 10 (10 mm): not in contact there.
    let _ = parity(&mut s, &call(json!({"clearance": 10, "contact_tolerance": 0.5})), true);
    let _ = parity(&mut s, &call(json!({"clearance": 0, "from": 0, "to": 0})), false);
    // Bad and huge values: refused the same way, or measured the same way.
    for (i, extra) in [
        json!({"step": 0}),
        json!({"step": 1e-300}),
        json!({"from": 1e300}),
        json!({"from": 0, "to": 1e300, "step": 1e300}),
        json!({"from": -1e300, "to": 0, "step": 1e300}),
        json!({"from": -0.0, "to": 0.0, "step": 1}),
        json!({"joint": "Nope"}),
        json!({"against": ["Nope"]}),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = parity(&mut s, &call(extra), i.is_multiple_of(2));
    }
    // Held at a limit: the box pass fails at the same position, having posed as many.
    run(&mut s, "joint.limits", json!({"joint": "Rail", "min": -5, "max": 10}));
    let (o, before, after) = parity(&mut s, &call(json!({})), false);
    assert!(o.is_err(), "{o:?}");
    assert_eq!(before, after, "{o:?}");
}

/// A small xorshift: the same calls on every run.
struct Rng(u64);

impl Rng {
    fn bits(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A value from `lo` up to `hi`, on a 1/8 mm grid, so positions land on faces and between.
    fn grid(&mut self, lo: f64, hi: f64) -> f64 {
        let cells = ((hi - lo) * 8.0) as u64;
        lo + (self.bits() % cells.max(1)) as f64 / 8.0
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.bits().is_multiple_of(n)
    }
}

/// Random slider sweeps (fixed seed): from, to, step, clearance, tolerance, `against` and
/// `ignore_after_contact`.
#[test]
fn random_joint_sweeps_match_the_reference() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    let mut rng = Rng(0x5EED_2821_6000_0001);
    for i in 0..12_usize {
        let mut p = json!({"occurrence": b, "joint": "Rail", "from": rng.grid(-12.0, 12.0), "to": rng.grid(-12.0, 12.0), "step": rng.grid(1.5, 8.0)});
        if rng.one_in(3) {
            p["clearance"] = json!(rng.grid(0.0, 12.0));
        }
        if rng.one_in(3) {
            p["contact_tolerance"] = json!(rng.grid(0.25, 2.0));
        }
        if rng.one_in(4) {
            p["against"] = json!(if rng.one_in(2) { ["BA"] } else { ["C"] });
        }
        if rng.one_in(4) {
            p["ignore_after_contact"] = json!(["BA"]);
        }
        let (o, before, after) = parity(&mut s, &p, !i.is_multiple_of(2));
        if pairs_tested(&o) > 0 {
            assert!(after < before, "{p}: {o:?}");
        } else {
            assert_eq!(after, before, "{p}: {o:?}");
        }
    }
}

/// A component with a 10 mm cube at `[x, y, 0]`.
fn block_at(s: &mut Session, component: &str, body: &str, x: f64, y: f64) {
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.create", json!({"name": component}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, y, 0], "body_name": body}));
}

/// An arm (`BB` at radius 40..50) turning about `[0, 5, 0]`, with grounded `BA` at the hub and
/// stationary `BF` in the corner of the united arc box (`[42..52, 46..56]`), which passes the
/// united-box test but stays ~8.7 mm clear at its single closest step (`45°`).
fn arm_with_far_corner_target() -> Session {
    let mut s = Session::default();
    block_at(&mut s, "A", "BA", -5.0, 0.0);
    block_at(&mut s, "B", "BB", 40.0, 0.0);
    block_at(&mut s, "F", "BF", 42.0, 46.0);
    let a = occurrence(&s, "A");
    let b = occurrence(&s, "B");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    let at = |o: u64| json!({"occurrence": o, "point": [0, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "name": "Hinge"}));
    s
}

/// A far body inside the united arc box of a 24-position hinge sweep is pruned once its
/// closest approach is seen (at most half the positions when starting at 0 deg, and exactly
/// once when starting at its closest angle, instead of all 24), with zero extra poses and a
/// bit-for-bit identical reply.
#[test]
fn a_hinge_far_body_in_united_arc_box_is_measured_once() {
    let mut s = arm_with_far_corner_target();
    let b = occurrence(&s, "B");
    let mut closest_at = None;
    for (i, p) in [
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 345, "step": 15, "against": ["BF"]}),
        json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 345, "step": 15, "against": ["BF"], "clearance": 5}),
    ]
    .iter()
    .enumerate()
    {
        let (o, _before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, p, i == 1);
        assert_eq!(steps(&o), 24, "{o:?}");
        assert_eq!(pairs_tested(&o), 1, "BF lies inside the united arc box: {o:?}");
        assert_eq!(before_m, 24, "reference measured every position: {o:?}");
        assert!(after_m <= 12, "far body must be pruned over at least half the sweep ({after_m} <= 12): {o:?}");
        assert_eq!(after_poses, 24, "no extra poses: {o:?}");
        if closest_at.is_none() {
            closest_at = o.as_ref().ok().and_then(|v| v["pairs"][0]["at"].as_f64());
        }
    }
    let start = closest_at.expect("closest angle of BF");
    let from_closest = json!({"occurrence": b, "joint": "Hinge", "from": start, "to": start + 345.0, "step": 15, "against": ["BF"]});
    let (o, _before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, &from_closest, false);
    assert_eq!(steps(&o), 24, "{o:?}");
    assert_eq!(pairs_tested(&o), 1, "BF lies inside the united arc box: {o:?}");
    assert_eq!(before_m, 24, "reference measured every position: {o:?}");
    assert_eq!(after_m, 1, "starting at closest approach ({start} deg) measures the far body only once: {o:?}");
    assert_eq!(after_poses, 24, "no extra poses: {o:?}");
}

/// Slider (`Motion::Slide`) sweeps prune far positions, preserve earliest-step `at` ties, and
/// match the reference to the bit.
#[test]
fn a_slide_sweep_prunes_far_positions_and_matches_the_reference() {
    let mut s = three_blocks();
    let b = occurrence(&s, "B");
    for (i, p) in [
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "clearance": 5, "contact_tolerance": 0.5}),
        json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 80, "step": 10, "ignore_after_contact": ["BA"]}),
        // Symmetric tie: passing beside BA at y = -30..30 hits the same minimum gap at -10..10,
        // while the outer trailing steps (20..30) are pruned.
        json!({"occurrence": b, "direction": [0, 1, 0], "from": -30, "to": 30, "step": 5, "clearance": 12}),
    ]
    .iter()
    .enumerate()
    {
        let (o, before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, p, !i.is_multiple_of(2));
        assert!(pairs_tested(&o) > 0, "{p}: {o:?}");
        assert!(after_m < before_m, "expected fewer measurements ({before_m} -> {after_m}) for {p}: {o:?}");
        assert_eq!(after_poses, before_poses, "slide poses every step ({before_poses} vs {after_poses}) for {p}: {o:?}");
    }
    // Single-pair slide moving past BA must skip measuring the trailing clear steps.
    let single = json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 60, "step": 5, "against": ["BA"]});
    let (_, before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, &single, false);
    assert_eq!(after_poses, before_poses, "slide poses every step: {before_poses} vs {after_poses}");
    assert!(after_m < before_m, "pruned trailing slide steps must not be measured: {before_m} -> {after_m}");
}

/// A `Motion::Slide` sweep on an occurrence held by a joint is still refused with the same error
/// even when every live pair at the non-zero position is pruned by its per-position box gap.
#[test]
fn a_held_occurrence_slide_is_still_refused_when_all_positions_are_pruned() {
    let mut s = hinge();
    let b = occurrence(&s, "B");
    // At x = 0 (`pose` does not translate), BB is 10 mm from BA (within clearance 12, tested).
    // At x = 100, BB's shifted box is 110 mm away (> max(12, 10)), so every pair is pruned;
    // the slide must still pose x = 100 and refuse because the revolute joint holds B: on its
    // single trial pose, before position 0 is measured (#32749).
    let p = json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 100, "clearance": 12, "against": ["BA"]});
    let (o, before_poses, after_poses) = parity(&mut s, &p, false);
    let err = o.expect_err("held occurrence slide must be refused");
    assert!(err.contains("joints hold the occurrence"), "unexpected error: {err}");
    assert_eq!(after_poses, 1, "refused on the single trial pose");
    assert_eq!(before_poses, 2, "the reference posed position 0 before failing at x = 100");
}

/// Seeded random sweeps across both `Motion::Slide` and `Motion::Joint` (revolute) with multiple
/// moving and target bodies, overlaps, contacts, clear gaps, ties, `clearance`,
/// `contact_tolerance`, and `ignore_after_contact`: every reply matches the reference to the bit.
#[test]
fn seeded_random_sweeps_match_the_reference_to_the_bit() {
    let mut slide_s = Session::default();
    block_at(&mut slide_s, "A", "BA", 0.0, 0.0);
    block_at(&mut slide_s, "B", "BB", 20.0, 0.0);
    run(&mut slide_s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 22, 0], "body_name": "BB2"}));
    block_at(&mut slide_s, "C", "BC", -25.0, 5.0);
    block_at(&mut slide_s, "D", "BD", 5.0, 28.0);
    let slide_b = occurrence(&slide_s, "B");

    let mut hinge_s = arm_with_far_corner_target();
    run(&mut hinge_s, "component.activate", json!({"component": "B"}));
    run(&mut hinge_s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [25, 0, 0], "body_name": "BB2"}));
    block_at(&mut hinge_s, "H", "BH", -48.0, 2.0);
    block_at(&mut hinge_s, "C", "BC", 0.0, -35.0);
    let hinge_b = occurrence(&hinge_s, "B");

    let mut rng = Rng(0x5EED_3274_7000_0001);
    let mut total_before = 0u64;
    let mut total_after = 0u64;

    for i in 0..8_usize {
        let dir = if rng.one_in(2) { [-1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let mut p = json!({
            "occurrence": slide_b,
            "direction": dir,
            "from": rng.grid(-30.0, 30.0),
            "to": rng.grid(-30.0, 30.0),
            "step": rng.grid(4.0, 14.0),
        });
        if rng.one_in(2) {
            p["clearance"] = json!(rng.grid(0.0, 12.0));
        }
        if rng.one_in(3) {
            p["contact_tolerance"] = json!(rng.grid(0.5, 2.0));
        }
        if rng.one_in(3) {
            p["ignore_after_contact"] = json!(if rng.one_in(2) { ["BA"] } else { ["BC"] });
        }
        let (_, _, _, bm, am) = parity_measurements(&mut slide_s, &p, !i.is_multiple_of(2));
        total_before += bm;
        total_after += am;
    }

    for i in 0..8_usize {
        let mut p = json!({
            "occurrence": hinge_b,
            "joint": "Hinge",
            "from": rng.grid(-90.0, 270.0),
            "to": rng.grid(-90.0, 360.0),
            "step": rng.grid(20.0, 60.0),
            "against": ["BF", "BH", "BC"],
        });
        if rng.one_in(2) {
            p["clearance"] = json!(rng.grid(0.0, 10.0));
        }
        if rng.one_in(3) {
            p["contact_tolerance"] = json!(rng.grid(1.0, 4.0));
        }
        if rng.one_in(3) {
            p["ignore_after_contact"] = json!(["BH"]);
        }
        let (_, _, _, bm, am) = parity_measurements(&mut hinge_s, &p, !i.is_multiple_of(2));
        total_before += bm;
        total_after += am;
    }

    assert!(total_after < total_before, "expected random sweeps to prune measurements ({total_before} -> {total_after})");
}

/// Sliding a grounded occurrence (`BA`) can carry another occurrence (`BB`) along via joints (`Rail`):
/// `BB`'s moved world box must be read from each posed state so the pair is never wrongly pruned.
#[test]
fn a_slide_that_carries_a_joined_part_matches_the_reference() {
    let mut s = slider();
    let a = occurrence(&s, "A");

    let two_step = json!({"occurrence": a, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 100, "clearance": 12, "against": ["BB"]});
    let (o, before_poses, after_poses, before_m, after_m) = parity_measurements(&mut s, &two_step, false);
    assert_eq!(after_poses, before_poses);
    assert_eq!(after_m, before_m);
    let reply = o.expect("parity sweep ok");
    let intervals = reply["pairs"][0]["overlap_intervals"].as_array().unwrap();
    assert_eq!(intervals.len(), 1, "{reply}");
    assert_eq!(intervals[0][0], 0.0, "{reply}");
    assert_eq!(intervals[0][1], 100.0, "{reply}");

    let multi_step = json!({"occurrence": a, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 25, "clearance": 12, "against": ["BB"]});
    let (o, bp, ap, bm, am) = parity_measurements(&mut s, &multi_step, true);
    assert_eq!((ap, am), (bp, bm));
    let reply = o.unwrap();
    assert_eq!(reply["pairs"][0]["overlap_intervals"], json!([[0.0, 100.0]]), "{reply}");

    let refined = json!({"occurrence": a, "direction": [1, 0, 0], "from": 0, "to": 100, "step": 25, "clearance": 12, "contact_tolerance": 0.5, "against": ["BB"]});
    let (o, bp, ap, bm, am) = parity_measurements(&mut s, &refined, false);
    assert_eq!((ap, am), (bp, bm));
    assert!(o.is_ok());
}

/// A joint sweep whose `positions * bodies` exceeds the kept-box cap stops storing rows beyond
/// the cap and measures remaining positions without pruning, preserving bit-for-bit parity.
#[test]
fn joint_sweep_past_kept_box_limit_keeps_exact_parity_without_pruning() {
    let mut s = slider();
    let b = occurrence(&s, "B");
    // Two bodies take part (`BB` moves, against `BA`): with a limit of 4 boxes, 2 rows fit (steps 0 and 1).
    let _guard = pose_counts::BoxLimitGuard::set(4);
    let p = json!({"occurrence": b, "joint": "Rail", "from": -10, "to": 50, "step": 10, "against": ["BA"], "clearance": 12});
    let (o, _, _, before_m, after_m) = parity_measurements(&mut s, &p, false);
    assert!(o.is_ok());
    assert_eq!(pose_counts::take_kept_rows(), 2, "must cap kept rows at 4 / 2 = 2");
    // Step 0 (-10, min=0), step 1 (0, min=0), step 2 (10, min=0, row absent), step 3 (20, absent)... -> all 7 steps measured.
    assert_eq!(after_m, 7, "positions past kept box cap must be measured without pruning");
    assert_eq!(before_m, 7);
}

/// Positions posed, before and after: `cargo test -p solidcraft-engine --lib
/// cmd::sweep_clearance::pose_tests -- --ignored --nocapture`.
#[test]
#[ignore = "bench: prints the poses before and after"]
fn bench_sweep_clearance_poses() {
    let mut rows = Vec::new();
    let mut slid = slider();
    let b = occurrence(&slid, "B");
    let mut turned = hinge();
    let arm = occurrence(&turned, "B");
    let cases = [
        ("slider, 21 positions", &mut slid, json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 1})),
        ("hinge, 25 positions", &mut turned, json!({"occurrence": arm, "joint": "Hinge", "from": 0, "to": 360, "step": 15})),
    ];
    for (name, s, p) in cases {
        let (_, before, after) = parity(s, &p, false);
        rows.push((name, before, after));
    }
    let more = [
        ("slider refined, 5 positions", json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 5, "contact_tolerance": 0.05})),
        ("slider, 101 positions (past the placed)", json!({"occurrence": b, "joint": "Rail", "from": 10, "to": -10, "step": 0.2})),
        ("slide, 7 positions (unchanged)", json!({"occurrence": b, "direction": [-1, 0, 0], "from": 0, "to": 30, "step": 5})),
    ];
    for (name, p) in more {
        let (_, before, after) = parity(&mut slid, &p, false);
        rows.push((name, before, after));
    }
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, before, after) in rows {
        println!("| {name} | {before} poses | {after} poses | {:.2}x |", before as f64 / after.max(1) as f64);
    }
}

/// Restores profiler state when a profiling test finishes or unwinds.
struct ProfileGuard;

impl ProfileGuard {
    fn start() -> Self {
        solidcraft_profile::set_enabled(true);
        Self
    }
}

impl Drop for ProfileGuard {
    fn drop(&mut self) {
        solidcraft_profile::set_enabled(false);
    }
}

/// A grounded block `BA` (`x = 0..10, z = 0..10`), a moving component `B` holding `count` stacked
/// 10 mm cubes `BB0..BB{count-1}` (`x = 20..30, z = 15*k..15*k+10`) on revolute joint `Hinge`
/// about `[15, 5, 0]`, and a far block `BC` (`x = -80..-70`). The joint is flipped: its two origins
/// have the same z, so unflipped it would turn `B` upside down, under `BA`, before any sweep.
fn multi_body_hinge(count: usize, cylinders: bool) -> Session {
    let mut s = Session::default();
    block(&mut s, "A", "BA", 0.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "B"}));
    for k in 0..count {
        let z = (k as f64) * 15.0;
        let name = format!("BB{k}");
        if cylinders {
            run(&mut s, "solid.cylinder", json!({"base": [25.0, 5.0, z], "radius": 4.0, "height": 8.0, "body_name": name}));
        } else {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20.0, 0.0, z], "body_name": name}));
        }
    }
    block(&mut s, "C", "BC", -80.0);
    let a = occurrence(&s, "A");
    let b = occurrence(&s, "B");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    let at = |o: u64| json!({"occurrence": o, "point": [15, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": "Hinge"}));
    s
}

fn release_all_forms(s: &Session) {
    for body in &s.model.state().bodies {
        body.body.release_kernel_form();
    }
    if let Ok(world) = s.world_state() {
        for body in &world.bodies {
            body.body.release_kernel_form();
        }
    }
}

fn span_count(report: &solidcraft_profile::Report, name: &str) -> u64 {
    report.rows.iter().filter(|row| row.name == name).map(|row| row.count).sum()
}

/// #32748: a revolute sweep over non-axis-aligned positions must box moving bodies from their
/// template's cached exact bounds rather than converting every body to an SMLib B-rep at every
/// position. The profiler counts for the whole process, the other tests' conversions included, so
/// the counts are read in a child process of its own.
#[test]
fn a_hinge_sweep_avoids_repeated_exact_brep_conversions_across_positions() {
    const TEST: &str = "cmd::sweep_clearance::pose_tests::a_hinge_sweep_avoids_repeated_exact_brep_conversions_across_positions";
    const CHILD: &str = "SOLIDCRAFT_SWEEP_PROFILE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}\n{stdout}\n{stderr}", output.status);
        assert!(stdout.contains("test result: ok. 1 passed; 0 failed;"), "the child must run the test: {stdout}");
        return;
    }
    let _serial = crate::schema::diagnostics::PROFILE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut s = multi_body_hinge(6, false);
    let b = occurrence(&s, "B");
    release_all_forms(&s);

    let _guard = ProfileGuard::start();

    // Cold sweep across 10 non-axis-aligned positions (5°..50°): at most 1 template conversion per
    // body (never 6 * 10 = 60).
    let mark1 = solidcraft_profile::mark();
    let r1 = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": 5, "to": 50, "step": 5, "against": ["BC"]}));
    let rep1 = mark1.report();
    assert_eq!((r1["steps"].as_u64(), r1["pairs_tested"].as_u64(), r1["pairs_culled"].as_u64()), (Some(10), Some(0), Some(6)), "{r1}");
    let breps1 = span_count(&rep1, "BrepFromFlat");
    let exacts1 = span_count(&rep1, "exact_bounds");
    assert!(breps1 <= 7, "expected at most 7 template BrepFromFlat conversions across 6 bodies x 10 poses, got {breps1}");
    assert!(exacts1 <= 1, "expected at most 1 exact_bounds call (non-lazy fixed body), got {exacts1}");

    // Second sweep at 10 brand-new non-axis-aligned angles (7.5°..52.5°): template bounds are
    // already cached, so zero additional exact conversions or exact_bounds calls occur.
    let mark2 = solidcraft_profile::mark();
    let r2 = run(&mut s, SWEEP, json!({"occurrence": b, "joint": "Hinge", "from": 7.5, "to": 52.5, "step": 5, "against": ["BC"]}));
    let rep2 = mark2.report();
    assert_eq!((r2["steps"].as_u64(), r2["pairs_tested"].as_u64(), r2["pairs_culled"].as_u64()), (Some(10), Some(0), Some(6)), "{r2}");
    let breps2 = span_count(&rep2, "BrepFromFlat");
    let exacts2 = span_count(&rep2, "exact_bounds");
    assert_eq!(breps2, 0, "expected 0 BrepFromFlat conversions on warm templates across 10 new angles, got {breps2}");
    assert_eq!(exacts2, 0, "expected 0 exact_bounds calls on warm templates across 10 new angles, got {exacts2}");
}

/// #32748: multi-body hinge sweeps with overlaps, near-clearance gaps, culled bodies and contact
/// refinement produce the exact same numerical results as the reference implementation.
#[test]
fn multi_body_hinge_sweep_matches_reference_numerically() {
    let mut s = multi_body_hinge(6, false);
    let b = occurrence(&s, "B");
    // `BB0` turns into `BA`; `BB1` passes 5 mm above it, tested only with the 6 mm clearance.
    for (p, tested) in [
        (json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 180, "step": 15, "contact_tolerance": 0.5}), 1),
        (json!({"occurrence": b, "joint": "Hinge", "from": 10, "to": 170, "step": 20, "clearance": 6.0}), 2),
    ] {
        let (o, _, _) = parity(&mut s, &p, true);
        assert_eq!(pairs_tested(&o), tested, "{p}: {o:?}");
        let reply = o.as_ref().expect("sweep succeeds");
        assert_eq!(reply["pairs"][0]["min_clearance"].as_f64(), Some(0.0), "{reply}");
    }
}

/// Stops the sweep once its box pass is done.
struct AfterTheBoxes;

impl solidcraft_kernel::watch::Watch for AfterTheBoxes {
    fn cancelled(&self) -> bool {
        pose_counts::boxed()
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

/// #32751: an occurrence of more bodies than a sweep keeps placed is still posed once per
/// position, and the whole reply is the one of a sweep that keeps no copy.
#[test]
fn a_sweep_of_many_bodies_poses_each_position_once() {
    const BODIES: usize = MAX_KEPT_PLACEMENTS + 1;
    let mut s = multi_body_hinge(BODIES, false);
    let b = occurrence(&s, "B");
    assert_eq!(placed_positions(BODIES), 0);
    let p = json!({"occurrence": b, "joint": "Hinge", "from": 0, "to": 180, "step": 60, "clearance": 6});
    let (o, before, after) = parity(&mut s, &p, true);
    assert_eq!((steps(&o), before, after), (4, 8, 4), "{o:?}");

    // Worked out by hand. The cubes are 5 to 15 mm from the axis at (15, 5). `BB0` is level with
    // `BA` (x 0 to 10): 10 mm off at 0; at 60 its nearest corner is at x = 15 + 5 cos 60 - 5 sin 60
    // = 13.17, y = 5 + 5 sin 60 + 5 cos 60 = 11.83, so 3.66 mm from the edge of `BA` at (10, 10); in
    // it at 120 and 180. `BB1` is 5 mm above: hypot(3.66, 5) = 6.2 mm off at 60, 5 mm at 120 and
    // 180. `BB2` is 20 mm above, and `BC` 60 mm or more away: every other pair is culled.
    let (reply, poses) = whole_reply(&mut s, &p);
    assert_eq!(poses, 4, "{reply}");
    assert_eq!((&reply["pairs_tested"], &reply["pairs_culled"]), (&json!(2), &json!(2 * BODIES - 2)), "{reply}");
    let [low, above] = reply["pairs"].as_array().unwrap().as_slice() else { panic!("{reply}") };
    assert_eq!((&low["a"], &low["b"], &low["min_clearance"], &low["at"]), (&json!("BB0"), &json!("BA"), &json!(0.0), &json!(120.0)), "{reply}");
    assert_eq!((&low["overlap_intervals"], &low["first_contact"]), (&json!([[60.0, 180.0]]), &json!(60.0)), "{reply}");
    assert_eq!((&above["a"], &above["b"]), (&json!("BB1"), &json!("BA")), "{reply}");
    assert!((above["min_clearance"].as_f64().unwrap() - 5.0).abs() < 1e-6, "{reply}");
    assert_eq!((&above["overlap_intervals"], &above["first_contact"]), (&json!([[120.0, 180.0]]), &json!(120.0)), "{reply}");

    // Refined to 20 degrees, each pair's 60 degrees before its first contact are halved twice, at
    // positions of its own: four more poses.
    let mut refined = p.clone();
    refined["contact_tolerance"] = json!(20);
    for (p, kept_poses) in [(&p, 4), (&refined, 8)] {
        let (kept, poses) = whole_reply(&mut s, p);
        assert_eq!(poses, kept_poses, "{kept}");
        let _guard = pose_counts::DesignLimitGuard::set(0);
        let (posed_again, poses) = whole_reply(&mut s, p);
        assert!(poses >= kept_poses + 4, "every position posed again: {poses}");
        assert_eq!(kept.to_string(), posed_again.to_string(), "{p}");
    }

    // Stopped with every position kept and none measured: refused, and the next sweep is the same.
    pose_counts::take_kept_rows();
    pose_counts::take();
    let stopped = solidcraft_kernel::watch::watching(Arc::new(AfterTheBoxes), || super::sweep_clearance(&mut s, &p));
    assert!(stopped.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(pose_counts::take(), 4);
    assert_eq!(whole_reply(&mut s, &p).0.to_string(), reply.to_string());
}

/// #32748: an elongated bar that only touches a fixed obstacle at non-axis-aligned angles is never
/// falsely culled by conservative bounds and matches the reference contact to the bit.
#[test]
fn rotated_bar_grazing_obstacle_is_never_falsely_culled() {
    let mut s = Session::default();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "A"}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 10, "corner": [12, 22, 0], "body_name": "BA"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "B"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 4, "height": 10, "corner": [20, 3, 0], "body_name": "Bar"}));
    let a = occurrence(&s, "A");
    let b = occurrence(&s, "B");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    let at = |o: u64| json!({"occurrence": o, "point": [15, 5, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": "Hinge"}));

    // Worked out by hand: the bar, 2 mm to each side of its axis, is clear of `BA` at 60 and 70
    // degrees and in it at 75, 85, 90 and 105.
    for (p, overlaps) in [
        (json!({"occurrence": b, "joint": "Hinge", "from": 15, "to": 165, "step": 15, "contact_tolerance": 0.5}), json!([[75.0, 105.0]])),
        (json!({"occurrence": b, "joint": "Hinge", "from": 10, "to": 85, "step": 15}), json!([[85.0, 85.0]])),
    ] {
        let (o, _, _) = parity(&mut s, &p, true);
        let reply = o.as_ref().expect("sweep succeeds");
        assert_eq!(reply["pairs_tested"], 1, "{reply}");
        assert_eq!(reply["pairs"][0]["min_clearance"].as_f64(), Some(0.0), "{reply}");
        assert_eq!(reply["pairs"][0]["overlap_intervals"], overlaps, "{reply}");
        assert!(reply["pairs"][0]["first_contact"].as_f64().is_some(), "{reply}");
    }
}

/// #32748: a 45°-tilted bar driven around `-45°` (so its exact box sits horizontally along X
/// while its rotated conservative template box expands into `BA` at `y = 5..11`) must cull
/// `(Bar, BA)` in the second exact pass and match `old_sweep_clearance` on `pairs`,
/// `pairs_tested`, and `pairs_culled` — both when all pairs cull and when another body `BH` hits.
fn tilted_bar_session(placed_horizontal: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 10, "corner": [8, 5, 0], "body_name": "BA"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [12, -2, 0], "body_name": "BH"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[1, -1], [21, 19], [19, 21], [-1, 1]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Bar"}));
    let a = occurrence(&s, "A");
    let b = occurrence(&s, "B");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    if placed_horizontal {
        run(&mut s, "occurrence.move", json!({"occurrence": b, "axis": [0, 0, 1], "angle": "-45 deg", "capture": true}));
    } else {
        let at = |o: u64| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
        run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true, "name": "Hinge"}));
    }
    s
}

#[test]
fn rotated_bar_broad_overlap_exact_cull_matches_reference() {
    let mut s = tilted_bar_session(false);
    let b = occurrence(&s, "B");
    let p_cull = json!({"occurrence": b, "joint": "Hinge", "from": -47, "to": -43, "step": 2, "against": ["BA"]});
    let (o_cull, _, _) = parity(&mut s, &p_cull, true);
    let r_cull = o_cull.as_ref().expect("joint sweep succeeds");
    assert_eq!(r_cull["pairs"], json!([]), "{r_cull}");
    assert_eq!(r_cull["pairs_tested"], 0, "{r_cull}");
    assert_eq!(r_cull["pairs_culled"], 1, "{r_cull}");

    let p_mix = json!({"occurrence": b, "joint": "Hinge", "from": -47, "to": -43, "step": 2, "against": ["BA", "BH"]});
    let (o_mix, _, _) = parity(&mut s, &p_mix, false);
    let r_mix = o_mix.as_ref().expect("joint sweep succeeds");
    assert_eq!(r_mix["pairs_tested"], 1, "{r_mix}");
    assert_eq!(r_mix["pairs_culled"], 1, "{r_mix}");
    assert_eq!(r_mix["pairs"][0]["b"], "BH", "{r_mix}");
    assert_eq!(r_mix["pairs"][0]["overlap_intervals"], json!([[-47.0, -43.0]]), "{r_mix}");
}

/// #32748: the same rotated-template broad overlap / exact cull under `Motion::Slide` on an
/// occurrence placed rotated by `-45°`.
#[test]
fn slide_rotated_body_broad_overlap_exact_cull_matches_reference() {
    let mut s = tilted_bar_session(true);
    let b = occurrence(&s, "B");
    let p_cull = json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 10, "step": 5, "against": ["BA"]});
    let (o_cull, _, _) = parity(&mut s, &p_cull, true);
    let r_cull = o_cull.as_ref().expect("slide sweep succeeds");
    assert_eq!(r_cull["pairs"], json!([]), "{r_cull}");
    assert_eq!(r_cull["pairs_tested"], 0, "{r_cull}");
    assert_eq!(r_cull["pairs_culled"], 1, "{r_cull}");

    let p_mix = json!({"occurrence": b, "direction": [1, 0, 0], "from": 0, "to": 10, "step": 5, "against": ["BA", "BH"]});
    let (o_mix, _, _) = parity(&mut s, &p_mix, false);
    let r_mix = o_mix.as_ref().expect("slide sweep succeeds");
    assert_eq!(r_mix["pairs_tested"], 1, "{r_mix}");
    assert_eq!(r_mix["pairs_culled"], 1, "{r_mix}");
    assert_eq!(r_mix["pairs"][0]["b"], "BH", "{r_mix}");
}

/// #32748 A/B benchmark: 60 moving cylinders across 13 positions, both all-culled and partial-survival.
/// Compare `main` production files vs branch production files in alternating passes with
/// `cargo test -p solidcraft-engine --release --lib hinge_sweep_exact_bounds_bench -- --ignored --nocapture`.
#[test]
#[ignore = "bench: timing and BrepFromFlat counts for #32748"]
fn hinge_sweep_exact_bounds_bench() {
    let _serial = crate::schema::diagnostics::PROFILE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _guard = ProfileGuard::start();

    let run_case = |label: &str, s: &mut Session, p_cold: &Value, p_warm: &Value| {
        release_all_forms(s);
        let mark_cold = solidcraft_profile::mark();
        let t0 = std::time::Instant::now();
        let (out_cold, _) = outcome(super::sweep_clearance(s, p_cold));
        let ms_cold = t0.elapsed().as_secs_f64() * 1000.0;
        let rep_cold = mark_cold.report();

        let mark_warm = solidcraft_profile::mark();
        let t1 = std::time::Instant::now();
        let (out_warm, _) = outcome(super::sweep_clearance(s, p_warm));
        let ms_warm = t1.elapsed().as_secs_f64() * 1000.0;
        let rep_warm = mark_warm.report();

        let r_cold = out_cold.expect("cold sweep succeeds");
        let r_warm = out_warm.expect("warm sweep succeeds");
        let (bc, ec) = (span_count(&rep_cold, "BrepFromFlat"), span_count(&rep_cold, "exact_bounds"));
        let (bw, ew) = (span_count(&rep_warm, "BrepFromFlat"), span_count(&rep_warm, "exact_bounds"));
        println!(
            "SWEEP_BENCH case={label}_cold bodies=60 steps={} pairs_tested={} pairs_culled={} brep_from_flat={bc} exact_bounds={ec} ms={ms_cold:.1}",
            r_cold["steps"], r_cold["pairs_tested"], r_cold["pairs_culled"]
        );
        println!(
            "SWEEP_BENCH case={label}_warm bodies=60 steps={} pairs_tested={} pairs_culled={} brep_from_flat={bw} exact_bounds={ew} ms={ms_warm:.1}",
            r_warm["steps"], r_warm["pairs_tested"], r_warm["pairs_culled"]
        );
    };

    let mut s_all = multi_body_hinge(60, true);
    let b_all = occurrence(&s_all, "B");
    run_case(
        "all_culled",
        &mut s_all,
        &json!({"occurrence": b_all, "joint": "Hinge", "from": 0, "to": 3, "step": 0.25, "against": ["BC"]}),
        &json!({"occurrence": b_all, "joint": "Hinge", "from": 0.125, "to": 3.125, "step": 0.25, "against": ["BC"]}),
    );

    let mut s_part = multi_body_hinge(60, true);
    run(&mut s_part, "component.activate", json!({"component": 0}));
    run(&mut s_part, "component.create", json!({"name": "Tall"}));
    run(&mut s_part, "solid.box", json!({"length": 10, "width": 10, "height": 150, "corner": [0, 0, 0], "body_name": "BA_tall"}));
    let tall = occurrence(&s_part, "Tall");
    run(&mut s_part, "occurrence.ground", json!({"occurrence": tall, "grounded": true}));
    let b_part = occurrence(&s_part, "B");
    run_case(
        "partial_survive",
        &mut s_part,
        &json!({"occurrence": b_part, "joint": "Hinge", "from": 0, "to": 180, "step": 15, "against": ["BA_tall"]}),
        &json!({"occurrence": b_part, "joint": "Hinge", "from": 7.5, "to": 187.5, "step": 15, "against": ["BA_tall"]}),
    );
}

/// `inspect.sweep_clearance` as it was before #28216, unchanged but for the paths of its
/// sibling modules: the reference the command is checked against.
fn old_sweep_clearance(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    let number = |k: &str| num(p, k).ok_or_else(|| bad(CMD, format!("`{k}` must be a finite number")));
    let (from, to, step) = (number("from")?, number("to")?, number("step")?);
    if step <= 0.0 {
        return Err(bad(CMD, "`step` must be above 0"));
    }
    let optional = |k: &str, above: bool, max: f64| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => match num(p, k) {
                Some(v) if (0.0..=max).contains(&v) && (!above || v > 0.0) => Ok(Some(v)),
                _ if above => Err(bad(CMD, format!("`{k}` must be a number above 0 and at most {max}"))),
                _ => Err(bad(CMD, format!("`{k}` must be a number from 0 to {max}"))),
            },
        }
    };
    let threshold = optional("clearance", false, MAX_CLEARANCE)?.unwrap_or(0.0);
    let tolerance = optional("contact_tolerance", true, 1e6)?;

    // The positions: from, from ± step, …, and to.
    let intervals = ((to - from).abs() / step).floor();
    if intervals >= MAX_STEPS as f64 {
        return Err(bad(CMD, format!("at most {MAX_STEPS} positions: raise `step` or bring `from` and `to` closer")));
    }
    let sign = if to >= from { 1.0 } else { -1.0 };
    let mut positions: Vec<f64> = (0..=intervals as usize).map(|k| from + sign * step * k as f64).collect();
    if positions.last().is_some_and(|last| (to - last).abs() > 1e-9) {
        positions.push(to);
    }
    if positions.len() > MAX_STEPS {
        return Err(bad(CMD, format!("at most {MAX_STEPS} positions: raise `step` or bring `from` and `to` closer")));
    }
    let cache: Arc<Mutex<PairCache>> = Arc::default();
    let cancelled = || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());

    let occurrence = crate::cmd::joints::occurrence_id(s, p.get("occurrence"), CMD)?;
    if occurrence == 0 {
        return Err(bad(CMD, "`occurrence` must be an occurrence: the root does not move"));
    }
    let given = |k: &str| !p.get(k).is_none_or(Value::is_null);
    let motion = match (given("direction"), given("joint")) {
        (true, false) => {
            let direction = p.get("direction").and_then(direction3).ok_or_else(|| bad(CMD, "`direction` must be a direction [x, y, z]"))?;
            let direction = solidcraft_doc::unit_direction(direction).ok_or_else(|| bad(CMD, "`direction` must not be zero"))?;
            Motion::Slide { occurrence, direction }
        }
        (false, true) => Motion::Joint { id: crate::cmd::joints::joint_id(s, p.get("joint"), CMD)? },
        _ => return Err(bad(CMD, "give exactly one of `direction` (a translation) and `joint` (a joint to drive)")),
    };

    // The bodies, in world placement, and the occurrences they sit in.
    let world = s.world_state()?;
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let solid: Vec<&solidcraft_doc::ModelBody> = world.bodies.iter().filter(|b| !b.body.is_mesh()).collect();
    if solid.len() > MAX_BODIES {
        return Err(bad(CMD, format!("at most {MAX_BODIES} bodies")));
    }
    let under = |id: u64| -> Vec<String> {
        solid.iter().filter(|b| paths.get(&b.name).is_some_and(|path| path.contains(&id))).map(|b| b.name.clone()).collect()
    };
    let resolve = |token: &str| -> Result<HashSet<String>> {
        if solid.iter().any(|b| b.name == token) {
            return Ok(HashSet::from([token.to_string()]));
        }
        let id = crate::cmd::joints::occurrence_id(s, Some(&Value::String(token.to_string())), CMD)
            .map_err(|_| bad(CMD, format!("no body or occurrence `{token}`")))?;
        let names = if id == 0 { Vec::new() } else { under(id) };
        if names.is_empty() {
            return Err(bad(CMD, format!("`{token}` holds no solid body")));
        }
        Ok(names.into_iter().collect())
    };
    let moving = under(occurrence);
    if moving.is_empty() {
        return Err(bad(CMD, "the occurrence holds no solid body to sweep"));
    }
    let moving_set: HashSet<&str> = moving.iter().map(String::as_str).collect();
    let candidates: Vec<String> = if given("against") {
        let mut out: Vec<String> = Vec::new();
        for token in string_list(CMD, p, "against")? {
            for name in resolve(&token)? {
                if !moving_set.contains(name.as_str()) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out.sort();
        out
    } else {
        let envelopes = crate::cmd::envelopes::Envelopes::of(s, &world);
        solid.iter().filter(|b| !moving_set.contains(b.name.as_str()) && envelopes.by_default(&b.name, false)).map(|b| b.name.clone()).collect()
    };

    let mut ignore = Ignore::default();
    match p.get("ignore_after_contact") {
        None | Some(Value::Null) => {}
        Some(v) => {
            let entries: Vec<&Value> = match v {
                Value::Array(list) => list.iter().collect(),
                one => vec![one],
            };
            let message = "`ignore_after_contact` must list bodies, occurrences and [a, b] pairs of them";
            if entries.len() > MAX_IGNORED {
                return Err(bad(CMD, format!("`ignore_after_contact` must list at most {MAX_IGNORED} entries")));
            }
            for entry in entries {
                match entry {
                    Value::String(name) => ignore.names.extend(resolve(name)?),
                    Value::Array(two) => match two.as_slice() {
                        [Value::String(x), Value::String(y)] => ignore.pairs.push((resolve(x)?, resolve(y)?)),
                        _ => return Err(bad(CMD, message)),
                    },
                    _ => return Err(bad(CMD, message)),
                }
            }
        }
    }

    // Each body's box over the whole travel: bodies whose boxes stay apart are never tested.
    let relevant: HashSet<&str> = moving.iter().chain(&candidates).map(String::as_str).collect();
    let mut swept: HashMap<String, Aabb3> = HashMap::new();
    match &motion {
        Motion::Slide { direction, .. } => {
            let (lowest, highest) = positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| (lo.min(x), hi.max(x)));
            for b in solid.iter().filter(|b| relevant.contains(b.name.as_str())) {
                let bx = world_box(b);
                let reach = if moving_set.contains(b.name.as_str()) {
                    shifted(&bx, *direction * lowest).union(&shifted(&bx, *direction * highest))
                } else {
                    bx
                };
                swept.insert(b.name.clone(), reach);
            }
        }
        Motion::Joint { .. } | Motion::Leg(_) => {
            for &x in &positions {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                let t = pose(s, &motion, x, &cache)?;
                let at = t.world_state()?;
                for b in at.bodies.iter().filter(|b| !b.body.is_mesh() && relevant.contains(b.name.as_str())) {
                    let bx = world_box(b);
                    let entry = swept.entry(b.name.clone()).or_insert(Aabb3::EMPTY);
                    *entry = entry.union(&bx);
                }
            }
        }
    }
    let mut tested: Vec<(String, String)> = Vec::new();
    for a in &moving {
        for b in &candidates {
            if let (Some(ba), Some(bb)) = (swept.get(a), swept.get(b))
                && box_gap(&ba.inflated(threshold + BOX_SLACK), bb) <= 0.0
            {
                tested.push((a.clone(), b.clone()));
            }
        }
    }
    let pairs_culled = (moving.len() * candidates.len()).saturating_sub(tested.len());
    if tested.len() > MAX_PAIRS {
        return Err(bad(CMD, format!("{} pairs to test, at most {MAX_PAIRS}: narrow `against`", tested.len())));
    }
    if tested.len().saturating_mul(positions.len()) > MAX_MEASUREMENTS {
        return Err(bad(
            CMD,
            format!(
                "{} pairs at {} positions is more than {MAX_MEASUREMENTS} measurements: raise `step` or narrow `against`",
                tested.len(),
                positions.len()
            ),
        ));
    }

    let mut states: Vec<PairState> = tested
        .iter()
        .map(|(a, b)| {
            let ignored = ignore.matches(a, b);
            PairState::new(a.clone(), b.clone(), ignored)
        })
        .collect();
    let mut measurements = 0usize;
    for &x in &positions {
        if cancelled() {
            return Err(bad(CMD, "cancelled"));
        }
        let live: Vec<(String, String)> = states.iter().filter(|st| !st.frozen).map(|st| (st.a.clone(), st.b.clone())).collect();
        if live.is_empty() {
            break;
        }
        let mut t = pose(s, &motion, x, &cache)?;
        let seen = measure(&mut t, &live)?;
        measurements += live.len();
        for st in states.iter_mut().filter(|st| !st.frozen) {
            let observed = seen.get(&key(&st.a, &st.b)).copied().unwrap_or(Seen::Unchecked);
            if st.observe(x, observed, threshold) && st.ignored {
                st.close_run();
                st.frozen = true;
            }
        }
    }

    // First contacts: the first position in contact, or with `contact_tolerance` the middle of
    // the interval, halved until it is that small, between it and the clear position before it.
    // Pairs whose intervals are the same are halved together, on one pose; the work stops, the
    // intervals left as they are, when the measurements run out.
    for st in &mut states {
        st.close_run();
    }
    let mut first_contacts: Vec<Option<f64>> = states.iter().map(|st| st.first.map(|(first, _)| first)).collect();
    let mut brackets: Vec<Option<(f64, f64)>> = states
        .iter()
        .map(|st| match (st.first, tolerance) {
            (Some((hi, Some(lo))), Some(_)) => Some((lo, hi)),
            _ => None,
        })
        .collect();
    let mut refinement_truncated = false;
    if let Some(tol) = tolerance {
        for _ in 0..MAX_REFINEMENTS {
            if refinement_truncated {
                break;
            }
            let mut groups: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
            for (i, bracket) in brackets.iter().enumerate() {
                if let Some((lo, hi)) = *bracket
                    && (hi - lo).abs() > tol
                {
                    groups.entry(((lo + hi) / 2.0).to_bits()).or_default().push(i);
                }
            }
            if groups.is_empty() {
                break;
            }
            for (bits, members) in groups {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                if measurements >= MAX_MEASUREMENTS {
                    refinement_truncated = true;
                    break;
                }
                let mid = f64::from_bits(bits);
                let listed: Vec<(String, String)> = members.iter().filter_map(|&i| states.get(i)).map(|st| (st.a.clone(), st.b.clone())).collect();
                let mut t = pose(s, &motion, mid, &cache)?;
                let seen = measure(&mut t, &listed)?;
                measurements += listed.len();
                for (&i, (a, b)) in members.iter().zip(&listed) {
                    let observed = seen.get(&key(a, b)).copied().unwrap_or(Seen::Unchecked);
                    if let Some(bracket) = brackets.get_mut(i) {
                        match (observed.in_contact(threshold), *bracket) {
                            (Some(true), Some((lo, _))) => *bracket = Some((lo, mid)),
                            (Some(false), Some((_, hi))) => *bracket = Some((mid, hi)),
                            // Not measurable here: the interval stays as it is, and is not halved again.
                            _ => {
                                if let (Some((lo, hi)), Some(first)) = (*bracket, first_contacts.get_mut(i)) {
                                    *first = Some((lo + hi) / 2.0);
                                }
                                *bracket = None;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut pairs: Vec<SweepPair> = Vec::new();
    for ((st, first), bracket) in states.into_iter().zip(first_contacts).zip(brackets) {
        let first_contact = match bracket {
            Some((lo, hi)) => Some((lo + hi) / 2.0),
            None => first,
        };
        pairs.push(SweepPair {
            a: st.a,
            b: st.b,
            min_clearance: st.min.map(|(least, _)| least),
            at: st.min.map(|(_, at)| at),
            from: None,
            to: None,
            overlap_intervals: st.intervals,
            first_contact,
            unchecked_steps: st.unchecked,
            min_clearance_at_least: None,
            min_clearance_at_most: None,
            too_close: None,
            certain: None,
            uncertain: None,
            exact: None,
        });
    }
    pairs.sort_by(|x, y| match (x.min_clearance, y.min_clearance) {
        (Some(m), Some(n)) => m.total_cmp(&n).then_with(|| (&x.a, &x.b).cmp(&(&y.a, &y.b))),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => (&x.a, &x.b).cmp(&(&y.a, &y.b)),
    });
    let reply = SweepClearance {
        intended: Vec::new(),
        pairs_tested: pairs.len(),
        pairs,
        steps: positions.len(),
        pairs_culled,
        measurements,
        refinement_truncated,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        sampling: String::new(),
        certain: None,
        unchecked: None,
        not_checked: Vec::new(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}
