use super::*;
use crate::Session;
use serde_json::json;

/// Long enough for every design here: a test that hits it has a real problem.
const LIMIT: Duration = Duration::from_secs(300);

/// A session with one block, `height` tall on a 10 × 20 mm base at the origin, named `Block`.
fn block(height: f64) -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 20, "height": height, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    s
}

/// The design file a save writes when it keeps no preview (a design too big for one).
fn file(s: &Session) -> Vec<u8> {
    crate::io::write_design_container(&s.doc).unwrap()
}

/// A session with one box per `(name, corner, size)`.
fn boxes(list: &[(&str, [f64; 3], [f64; 3])]) -> Session {
    let mut s = Session::default();
    for (name, o, d) in list {
        s.execute("solid.box", &json!({"length": d[0], "width": d[1], "height": d[2], "corner": o, "body_name": name})).unwrap();
    }
    s
}

/// A 10 mm cube at the origin named `name`.
fn cube(name: &str) -> Session {
    boxes(&[(name, [0.0; 3], [10.0; 3])])
}

/// [`cube`] with its edge along x at y = 0, z = 10 chamfered 1 mm.
fn chamfered(name: &str) -> Session {
    let mut s = cube(name);
    s.execute("solid.chamfer", &json!({"edges": [[5, 0, 10]], "distance": 1})).unwrap();
    s
}

/// [`compare_versions`] of two sessions' bodies.
fn compare(a: &Session, b: &Session, tolerance: Option<f64>) -> Result<VersionCompare, String> {
    compare_versions(&a.world_state().unwrap().bodies, &b.world_state().unwrap().bodies, tolerance)
}

fn area(m: &MeshData) -> f64 {
    let p = |i: u32| Vec3::new(m.positions[i as usize * 3], m.positions[i as usize * 3 + 1], m.positions[i as usize * 3 + 2]);
    m.triangles.chunks(3).map(|t| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).len() * 0.5).sum()
}

#[test]
fn version_compare_identical_is_unchanged() {
    let a = boxes(&[("Body 1", [0.0; 3], [10.0; 3]), ("Body 2", [20.0, 0.0, 0.0], [5.0, 6.0, 7.0])]);
    let r = compare(&a, &a, None).unwrap();
    assert!(!r.limited);
    assert_eq!(r.bodies.len(), 2);
    assert!(r.bodies.iter().all(|b| b.change == Change::Unchanged));
    assert!(r.pieces.iter().all(|p| p.change == Change::Unchanged));
    assert!((r.bodies[0].volume_a.unwrap() - 1000.0).abs() < 1e-6);
    assert!((r.bodies[1].volume_a.unwrap() - 210.0).abs() < 1e-6);
    assert!((0.001..=1.0).contains(&r.tolerance));
}

#[test]
fn version_compare_chamfer_is_a_thin_change() {
    let r = compare(&cube("Body 1"), &chamfered("Body 1"), None).unwrap();
    assert_eq!(r.bodies[0].change, Change::Changed);
    // The chamfer takes a 1 × 1 mm right triangle along the 10 mm edge: 5 mm³.
    assert!((r.bodies[0].volume_b.unwrap() - 995.0).abs() < 1e-6, "{:?}", r.bodies[0]);
    for side in [Side::A, Side::B] {
        let changed: f64 = r.pieces.iter().filter(|p| p.side == side && p.change == Change::Changed).map(|p| area(&p.mesh)).sum();
        let total: f64 = r.pieces.iter().filter(|p| p.side == side).map(|p| area(&p.mesh)).sum();
        // A loses a 1 mm strip on two faces (~20 mm²); B gains the 14 mm² chamfer: not the 600 mm² box.
        assert!(changed > 5.0 && changed < 40.0, "{side:?}: changed {changed} of {total}");
        assert!((total - 600.0).abs() < 10.0, "{side:?}: {total}");
    }
    // Split triangles meet corner to corner: no piece keeps a corner on another's edge, which
    // the viewport would draw as triangles of the wrong colour across a flat face.
    for p in &r.pieces {
        let point = |i: &u32| {
            let k = *i as usize * 3;
            Vec3::new(p.mesh.positions[k], p.mesh.positions[k + 1], p.mesh.positions[k + 2])
        };
        let at: HashSet<[u64; 3]> = p.mesh.triangles.iter().map(|i| key(point(i))).collect();
        for t in p.mesh.triangles.as_chunks::<3>().0 {
            for e in 0..3 {
                let mut inside = Vec::new();
                edge_points(point(&t[e]), point(&t[(e + 1) % 3]), &at, 0, &mut inside);
                assert!(inside.is_empty(), "{:?} {:?}: a T-junction", p.side, p.change);
            }
        }
    }
}

#[test]
fn version_compare_added_and_removed() {
    let one = cube("Body 1");
    let two = boxes(&[("Body 1", [0.0; 3], [10.0; 3]), ("Body 2", [50.0, 0.0, 0.0], [2.0, 30.0, 1.0])]);
    let r = compare(&one, &two, None).unwrap();
    assert_eq!(r.bodies[0].body, "Body 2");
    assert_eq!(r.bodies[0].change, Change::Added);
    assert_eq!(r.bodies[0].volume_a, None);
    assert!(r.pieces.iter().any(|p| p.side == Side::B && p.change == Change::Added && p.body == "Body 2"));
    let r = compare(&two, &one, None).unwrap();
    assert_eq!(r.bodies[0].change, Change::Removed);
    assert_eq!(r.bodies[1].change, Change::Unchanged);
    assert!(r.pieces.iter().any(|p| p.side == Side::A && p.change == Change::Removed));
}

#[test]
fn version_compare_matches_a_renamed_body() {
    let r = compare(&cube("Bracket"), &cube("Body 7"), None).unwrap();
    assert_eq!(r.bodies.len(), 1);
    assert_eq!(r.bodies[0].change, Change::Unchanged);
    assert_eq!(r.bodies[0].body, "Bracket → Body 7");
}

#[test]
fn version_compare_a_mesh_body_is_its_own_surface() {
    // An imported mesh body has no exact faces: its triangles are measured against each other.
    let dir = std::env::temp_dir().join(format!("solidcraft-version-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let obj = dir.join("tetra.obj");
    std::fs::write(&obj, "v 0 0 0\nv 10 0 0\nv 0 10 0\nv 0 0 10\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n").unwrap();
    let mut s = Session::default();
    s.execute("file.insert_mesh", &json!({"path": obj})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let r = compare(&s, &s, None).unwrap();
    assert_eq!(r.bodies.len(), 1, "{:?}", r.bodies);
    assert_eq!(r.bodies[0].change, Change::Unchanged);
    // Against a B-rep box of another shape with the same name: changed.
    let name = s.world_state().unwrap().bodies[0].name.clone();
    let r = compare(&s, &cube(&name), None).unwrap();
    assert_eq!(r.bodies[0].change, Change::Changed, "{:?}", r.bodies);
}

#[test]
fn version_compare_hostile_input_never_panics() {
    let good = cube("Body 1");
    for t in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        assert!(compare(&good, &good, Some(t)).is_err());
    }
    // Empty versions.
    let r = compare(&Session::default(), &Session::default(), None).unwrap();
    assert!(r.bodies.is_empty() && r.pieces.is_empty());
    assert!(compare_design_bytes(b"not a design", b"", None, LIMIT).is_err());
}

#[test]
fn version_compare_round_trips_through_json() {
    let r = compare(&cube("Body 1"), &chamfered("Body 1"), None).unwrap();
    let json = serde_json::to_string(&r).unwrap();
    assert!(json.contains("\"changed\""));
    let back: VersionCompare = serde_json::from_str(&json).unwrap();
    assert_eq!(back.pieces.len(), r.pieces.len());
    assert_eq!(back.bodies[0].change, r.bodies[0].change);
    assert_eq!(back.tolerance, r.tolerance);
    assert_eq!(back.pieces[0].mesh, r.pieces[0].mesh);
}

#[test]
fn version_compare_two_saved_designs() {
    let (low, tall) = (file(&block(5.0)), file(&block(8.0)));
    let same = compare_design_bytes(&low, &low, None, LIMIT).unwrap();
    assert_eq!(same.bodies.len(), 1);
    assert_eq!(same.bodies[0].change, Change::Unchanged);
    assert!(same.warnings.is_empty(), "{:?}", same.warnings);
    let grew = compare_design_bytes(&low, &tall, None, LIMIT).unwrap();
    assert_eq!(grew.bodies[0].change, Change::Changed);
    assert!((grew.bodies[0].volume_a.unwrap() - 1000.0).abs() < 1e-6, "{:?}", grew.bodies[0]);
    assert!((grew.bodies[0].volume_b.unwrap() - 1600.0).abs() < 1e-6, "{:?}", grew.bodies[0]);
    // A plain JSON design compares with a container of the same design.
    let json = crate::io::write_design(&block(5.0).doc).unwrap();
    assert!(!crate::io::is_design_container(&json));
    assert_eq!(compare_design_bytes(&json, &low, None, LIMIT).unwrap().bodies[0].change, Change::Unchanged);
    // Bytes that aren't a design say which side they are.
    let err = compare_design_bytes(&low, b"not a design", None, LIMIT).unwrap_err();
    assert!(err.starts_with("version B"), "{err}");
}

/// The sample plate, with its holes and rounds, against a thicker one: the points are asked in
/// batches, so this takes seconds, not the minutes a call a point took.
#[test]
fn version_compare_the_sample_plate_made_thicker() {
    let plate = |thickness: &str| {
        let mut s = Session::default();
        s.run_script(&crate::sample::script()).unwrap();
        s.execute("parameters.change", &json!({"name": "thickness", "expression": thickness})).unwrap();
        file(&s)
    };
    let (thin, thick) = (plate("8 mm"), plate("10 mm"));
    let r = compare_design_bytes(&thin, &thick, None, Duration::from_secs(120)).unwrap();
    assert_eq!(r.bodies.len(), 1, "{:?}", r.bodies);
    assert_eq!(r.bodies[0].change, Change::Changed);
    assert!(r.bodies[0].volume_b.unwrap() > r.bodies[0].volume_a.unwrap(), "{:?}", r.bodies[0]);
    assert_eq!(compare_design_bytes(&thin, &thin, None, Duration::from_secs(120)).unwrap().bodies[0].change, Change::Unchanged);
}

#[test]
fn version_compare_a_design_with_more_than_a_hundred_bodies() {
    // 121 blocks: past what a design file keeps a preview for.
    let grid = || {
        let mut s = block(5.0);
        let p = json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 11, "spacing1": 30, "dir2": [0, 1, 0], "count2": 11, "spacing2": 30});
        s.execute("solid.pattern.rectangular", &p).unwrap();
        s
    };
    let a = grid();
    assert_eq!(a.world_state().unwrap().bodies.len(), 121);
    let mut b = grid();
    b.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [500, 0, 0], "body_name": "Extra"})).unwrap();
    let r = compare_design_bytes(&file(&a), &file(&b), None, LIMIT).unwrap();
    assert!(!r.limited);
    assert_eq!(r.bodies.len(), 122, "{:?}", r.bodies);
    assert_eq!((r.bodies[0].body.as_str(), r.bodies[0].change), ("Extra", Change::Added));
    assert!(r.bodies[1..].iter().all(|x| x.change == Change::Unchanged), "{:?}", r.bodies);
}

#[test]
fn version_compare_reads_a_design_saved_in_an_older_format() {
    // Saved by SolidCraft 0.56.0, an older format this build converts as it reads it. Nothing is
    // opened for editing, so the conversion needs no save and leaves nothing read-only.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-tube-rim-auto-0.56.0.sc");
    let old = std::fs::read(path).unwrap();
    let r = compare_design_bytes(&old, &old, None, LIMIT).unwrap();
    assert!(!r.bodies.is_empty() && r.bodies.iter().all(|x| x.change == Change::Unchanged), "{:?}", r.bodies);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // The same design with a block added, saved in this build's format.
    let mut s = Session::new(crate::io::read_design(&old).unwrap());
    s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [300, 0, 0], "body_name": "Extra"})).unwrap();
    let r = compare_design_bytes(&old, &file(&s), None, LIMIT).unwrap();
    assert_eq!((r.bodies[0].body.as_str(), r.bodies[0].change), ("Extra", Change::Added), "{:?}", r.bodies);
    assert!(r.bodies[1..].iter().all(|x| x.change == Change::Unchanged), "{:?}", r.bodies);
}

#[test]
fn version_compare_stops_at_its_time_limit() {
    let low = file(&block(5.0));
    let err = compare_design_bytes(&low, &low, None, Duration::ZERO).unwrap_err();
    assert!(err.contains("time limit"), "{err}");
}

#[test]
fn version_compare_charges_every_split_to_the_side() {
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    // The second triangle has a corner in the middle of the first one's edge, so the first becomes
    // a fan of four: three triangles more. The last one has no length anywhere and adds none.
    let tris = [[p(0.0, 0.0), p(4.0, 0.0), p(0.0, 4.0)], [p(2.0, 0.0), p(4.0, -1.0), p(4.0, 0.0)], [p(9.0, 9.0); 3]];
    let (mut budget, mut limited) = (4, false);
    assert_eq!(conform(&tris, &mut budget, &mut limited).len(), 6);
    assert_eq!((budget, limited), (1, false));
    // The next piece of the same side finds one left: it stays as it is, and says so.
    assert_eq!(conform(&tris, &mut budget, &mut limited).len(), 3);
    assert_eq!((budget, limited), (1, true));
}

#[test]
fn version_compare_a_cancel_gives_no_answer() {
    let a = cube("Body 1");
    let state = a.world_state().unwrap();
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    assert_eq!(stop.within(|| compare_versions(&state.bodies, &state.bodies, None)).unwrap_err(), STOPPED);
    // Two empty designs have no body to check between, only the end.
    assert_eq!(stop.within(|| compare_versions(&[], &[], None)).unwrap_err(), STOPPED);
}

/// A 10 mm box named `Broken` whose saved record `edit` changed, as a damaged file would hold it.
fn broken(edit: impl FnOnce(&mut solidcraft_kernel::api::record::brep::Brep)) -> ModelBody {
    use solidcraft_kernel::api::record::native;
    let good = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let mut saved = native::decode(&solidcraft_kernel::encode_native_body(&good).unwrap()).unwrap();
    edit(&mut saved.solid);
    let body = solidcraft_kernel::decode_native_body(&native::encode(&saved).unwrap()).unwrap();
    ModelBody::new("Broken".into(), body, 1)
}

#[test]
fn version_compare_names_a_body_with_nothing_to_draw() {
    use solidcraft_kernel::api::record::brep::Surface as On;
    let good = cube("Body 1").world_state().unwrap().bodies[0].clone();
    // Every face lies a millimetre off its own edges, so none of them can be drawn.
    let bad = broken(|b| {
        for face in &mut b.faces {
            let points = match &mut face.surface {
                On::Plane { origin, .. } => vec![origin],
                On::PlaneThrough { origin, u_point, v_point } => vec![origin, u_point, v_point],
                other => panic!("a box's face is a plane: {other:?}"),
            };
            points.into_iter().flatten().for_each(|x| *x += 1.0);
        }
    });
    assert_eq!(bad.mesh().triangle_count(), 0);
    let r = compare_versions(&[good.clone(), bad.clone()], std::slice::from_ref(&good), None).unwrap();
    assert_eq!(r.warnings, ["version A: body \"Broken\" has nothing to draw, so it is left out"]);
    // The other body still compares, and the one left out isn't called removed.
    assert_eq!(r.bodies.len(), 1, "{:?}", r.bodies);
    assert_eq!((r.bodies[0].body.as_str(), r.bodies[0].change), ("Body 1", Change::Unchanged));
    // Each side names its own.
    let r = compare_versions(&[good.clone(), bad.clone()], &[good, bad], None).unwrap();
    assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
    assert!(r.warnings[1].starts_with("version B: body \"Broken\""), "{:?}", r.warnings);
}

// Checked without a damaged body: the kernel now measures even a box with a 2 mm edge tolerance.
#[test]
fn version_compare_the_error_for_a_body_that_cannot_be_measured_names_it_and_its_side() {
    assert_eq!(unmeasured("B", "Broken", "no volume"), "version B: body \"Broken\" can't be measured: no volume");
}

#[test]
fn version_compare_only_edge_loops_trim_a_closed_surface() {
    use solidcraft_geom::UnitVec3;

    let ball = FaceSurface::Sphere { center: Vec3::ZERO, radius: 5.0 };
    let ring = FaceSurface::Torus { center: Vec3::ZERO, axis: UnitVec3::Z, major: 10.0, minor: 2.0 };
    let plane = FaceSurface::Plane { normal: UnitVec3::Z, point: Vec3::ZERO };
    let trimmed = [TopoLoop::Vertex(0), TopoLoop::Edges(vec![(0, true)])];
    for surface in [ball, ring] {
        assert_eq!(comparison_surface(surface, &[]), Some((surface, true)));
        assert_eq!(comparison_surface(surface, &[TopoLoop::Vertex(0)]), Some((surface, true)));
        assert_eq!(comparison_surface(surface, &trimmed), Some((surface, false)));
    }
    assert_eq!(comparison_surface(plane, &[]), None);
    assert_eq!(comparison_surface(plane, &trimmed), Some((plane, false)));
}

/// Exercise the face cache directly, past the shortcut for identical bodies.
#[test]
fn version_compare_keeps_face_order_and_all_local_tolerances() {
    let tol = 0.01;
    for (vertex, edge) in [(0.04, 0.02), (0.02, 0.04)] {
        let model = broken(|b| {
            b.vertices.last_mut().unwrap().tolerance = vertex;
            b.edges.last_mut().unwrap().tolerance = edge;
        });
        let body = &model.body;
        let faces = Faces::of(body, tol);
        let boxes = body.face_boxes().unwrap();
        assert_eq!(faces.surfaces.len(), 6);
        assert_eq!(boxes.len(), 6);
        for (f, bounds) in boxes.into_iter().enumerate() {
            let plane = solidcraft_kernel::face_surface(body, f).unwrap();
            assert_eq!(faces.surfaces[f], Some((plane, false)));
            assert_eq!(faces.boxes.as_ref().unwrap()[f], bounds.inflated(tol + 0.04));
        }
    }
}

#[test]
fn version_compare_needs_every_local_tolerance_to_exclude_faces() {
    assert_eq!(search_band(0.02, [].into_iter()), Some(0.02));
    assert_eq!(search_band(0.02, [Some(0.01)].into_iter()), Some(0.02));
    assert_eq!(search_band(0.02, [Some(0.04), None, Some(0.03)].into_iter()), None);
}

/// Every triangle of `s`'s one body measured against that same body, past the quick answer two equal
/// B-reps get: `(unchanged, changed, drawn)`.
fn against_itself(s: &Session, tol: f64) -> (usize, usize, usize) {
    let state = s.world_state().unwrap();
    let (mut limited, mut warnings) = (false, Vec::new());
    let all = bodies(&state.bodies, "A", &mut limited, &mut warnings).unwrap();
    let body = &all[0];
    let (mut budget, mut same, mut changed) = (MAX_OUTPUT, Vec::new(), Vec::new());
    let other = Surface::of(body, tol);
    let mut c = Classifier {
        own: &other,
        other: &other,
        tol,
        finest: 2.0 * tol,
        subdivide: true,
        budget: &mut budget,
        limited: &mut limited,
        seen: HashMap::new(),
    };
    c.run(&body.tris, &mut same, &mut changed).unwrap();
    assert!(!limited && warnings.is_empty());
    (same.len(), changed.len(), body.tris.len())
}

/// The flat triangles of a round body stand off it by more than the tolerance here. Its own faces
/// are what is measured, so it is unchanged and no triangle is split.
#[test]
fn version_compare_a_round_body_matches_itself_at_any_tolerance() {
    for (command, params, tol) in [
        ("solid.cylinder", json!({"radius": 10, "height": 20}), 0.005),
        ("solid.cylinder", json!({"radius": 3000, "height": 500}), 1.0),
        ("solid.sphere", json!({"radius": 10}), 0.005),
        ("solid.sphere", json!({"radius": 1000}), 1.0),
    ] {
        let mut s = Session::default();
        s.execute(command, &params).unwrap();
        let (same, changed, drawn) = against_itself(&s, tol);
        assert_eq!((same, changed), (drawn, 0), "{command} {params} at {tol}");
        assert_eq!(compare(&s, &s, Some(tol)).unwrap().bodies[0].change, Change::Unchanged);
    }
}

/// A ball 0.02 mm bigger is changed at a tolerance below that, though its flat triangles stand off
/// it by more, and unchanged at one above it.
#[test]
fn version_compare_a_slightly_bigger_ball() {
    let ball = |radius: f64| {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"radius": radius, "body_name": "Ball"})).unwrap();
        s
    };
    let (a, b) = (ball(10.0), ball(10.02));
    assert_eq!(compare(&a, &b, Some(0.01)).unwrap().bodies[0].change, Change::Changed);
    assert_eq!(compare(&a, &b, Some(0.03)).unwrap().bodies[0].change, Change::Unchanged);
}

/// A change far smaller than the pieces its outline is drawn with is still found.
#[test]
fn version_compare_a_tiny_change_on_a_big_body_is_found() {
    let plate = |hole: bool| {
        let mut s = boxes(&[("Plate", [0.0; 3], [400.0, 300.0, 10.0])]);
        if hole {
            s.execute("solid.cylinder", &json!({"diameter": 0.4, "height": 10, "base": [101.3, 77.7, 0], "operation": "cut", "targets": ["Plate"]}))
                .unwrap();
        }
        s
    };
    let r = compare(&plate(false), &plate(true), Some(0.01)).unwrap();
    assert_eq!(r.bodies[0].change, Change::Changed, "{:?}", r.bodies);
}
