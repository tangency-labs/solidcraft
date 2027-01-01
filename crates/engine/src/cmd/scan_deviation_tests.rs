use serde_json::{Value, json};
use solidcraft_geom::Vec3Geom as _;

use super::{ScanStanding, ScanVertex};
use crate::{Session, SurfaceAnalysis};
use cad_values::Vec3;

const COMMAND: &str = super::COMMAND;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The box and the triangle of #36509: 20 x 10 x 5 mm, its base centred at the origin, and one
/// triangle whose corners lie 0.25 mm below, on and 0.25 mm above its top.
fn box_and_scan(obj: &str) -> Session {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    // One folder a scan: the tests run beside one another.
    let dir = crate::tests::Folder::new(&format!("scan-map-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let path = dir.path("scan.obj");
    std::fs::write(&path, obj).unwrap();
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "corner": [-10, -5, 0], "body_name": "Box"})).unwrap();
    s.execute("file.insert_mesh", &json!({"path": path, "units": "mm"})).unwrap();
    s
}

const TRIANGLE: &str = "v -2 -1 4.75\nv 0 1 5\nv 2 -1 5.25\nf 1 3 2\n";

fn scan_name(s: &Session) -> String {
    s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone()
}

fn show(s: &mut Session, more: Value) -> crate::Result<Value> {
    let mut p = json!({"mesh": scan_name(s), "body": "Box"});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    s.execute(COMMAND, &p)
}

/// The value drawn at each corner of the scan, with the corner's height.
fn drawn(s: &Session) -> Vec<(f64, f32)> {
    let map = s.scan_deviation_kept().expect("measured");
    map.mesh.positions.iter().zip(map.values.iter()).map(|(p, v)| (p.z, *v)).collect()
}

/// #36509: the map replies with the numbers `pointcloud.deviation` gives for the same scan, and
/// colours each corner by its own distance. It is view state: no geometry changes and nothing to undo.
#[test]
fn a_scan_is_coloured_by_its_signed_distances() {
    let mut s = box_and_scan(TRIANGLE);
    s.param_check = crate::schema::ParamCheck::Strict;
    let before = (s.doc.to_json(), s.undo.len());
    let r = show(&mut s, json!({})).unwrap();
    let schema = crate::schema::output_schema_for::<super::ScanDeviationResult>().to_value();
    assert!(crate::schema::tests::conforms(&schema, &schema, &r), "{r}");
    assert_eq!(r["measuring"], false);
    let m = &r["measured"];
    let f = |key: &str| m[key].as_f64().unwrap();
    assert_eq!((m["signed"].as_bool(), m["sampled"].as_u64(), m["measured"].as_u64(), m["failed"].as_u64()), (Some(true), Some(3), Some(3), Some(0)));
    assert_eq!(m["within_tolerance"], 1);
    assert!(close(f("within_tolerance_fraction"), 1.0 / 3.0) && close(f("max_abs_mm"), 0.25), "{m}");
    assert!(close(f("mean_abs_mm"), 0.5 / 3.0) && close(f("rms_mm"), (0.125_f64 / 3.0).sqrt()), "{m}");
    let same = s.execute("pointcloud.deviation", &json!({"mesh": scan_name(&s), "body": "Box"})).unwrap();
    assert_eq!(*m, same);
    // Each corner's distance to the top at z = 5 is its height above it.
    let corners = drawn(&s);
    assert_eq!(corners.len(), 3);
    assert!(corners.iter().all(|(z, v)| (f64::from(*v) - (z - 5.0)).abs() < 1e-6), "{corners:?}");
    assert_eq!(s.analysis, Some(SurfaceAnalysis::Deviation { tolerance: 0.1, end: None }));
    assert!(close(s.scan_deviation_end().unwrap(), 0.25), "the colours end at the largest distance");
    assert!(close(r["end_mm"].as_f64().unwrap(), 0.25));
    // The body is drawn see-through, or the corner under its top would be hidden.
    assert!(s.display_opacity("Box") < 0.5 && close(s.display_opacity(&scan_name(&s)), 1.0));
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    assert_eq!(s.execute("inspect.analysis", &json!({})).unwrap()["active"], COMMAND);

    let off = s.execute(COMMAND, &json!({"clear": true})).unwrap();
    assert!(off["analysis"].is_null() && s.analysis.is_none() && s.scan_deviation_asked().is_none());
    assert!(close(s.display_opacity("Box"), 1.0));
}

/// The tolerance and the end of the colours count and draw what was measured: neither is measured
/// again, and both take a length in any unit.
#[test]
fn a_changed_tolerance_counts_the_same_measurement() {
    let mut s = box_and_scan(TRIANGLE);
    show(&mut s, json!({})).unwrap();
    let map = s.scan_deviation_kept().unwrap();
    let r = show(&mut s, json!({"tolerance": "0.03 cm", "end": "2 mm"})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&map, &s.scan_deviation_kept().unwrap()), "measured once");
    assert!(close(r["tolerance_mm"].as_f64().unwrap(), 0.3) && close(r["end_mm"].as_f64().unwrap(), 2.0), "{r}");
    assert_eq!(r["measured"]["within_tolerance"], 3, "all three lie within 0.3 mm");
    assert!(close(r["measured"]["tolerance_mm"].as_f64().unwrap(), 0.3));
    let analysis = s.analysis;
    for refused in [json!({"tolerance": 0}), json!({"tolerance": 0.2, "end": 0.2}), json!({"tolerance": 2000}), json!({"faces": [99]})] {
        assert!(show(&mut s, refused.clone()).is_err(), "{refused}");
        assert_eq!(s.analysis, analysis, "a refused call leaves the view as it was");
    }
    assert!(s.execute(COMMAND, &json!({"mesh": "Box", "body": "Box"})).is_err(), "a CAD body is no scan");
    let scan = scan_name(&s);
    assert!(s.execute(COMMAND, &json!({"mesh": scan, "body": scan})).is_err(), "a scan has no exact faces");
}

/// #36509: distances to a face set, or to a sheet, have no sign.
#[test]
fn a_face_set_and_a_sheet_are_measured_without_a_sign() {
    let mut s = box_and_scan(TRIANGLE);
    let top = {
        let st = s.world_state().unwrap();
        let body = &st.body("Box").unwrap().body;
        (0..body.face_count()).find(|f| body.face_centroid(*f).unwrap().is_some_and(|(_, c)| c.z > 4.9)).unwrap()
    };
    let r = show(&mut s, json!({"faces": [top]})).unwrap();
    assert_eq!(r["measured"]["signed"], false);
    assert!(r["measured"].get("outside").is_none_or(Value::is_null) && r["measured"].get("mean_signed_mm").is_none_or(Value::is_null), "{r}");
    assert!(drawn(&s).iter().all(|(z, v)| (f64::from(*v) - (z - 5.0).abs()).abs() < 1e-6));

    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "corner": [-10, -5, 0], "operation": "new", "body_name": "Open"}))
        .unwrap();
    s.execute("surface.unstitch", &json!({"body": "Open", "faces": [[0, 0, 5]]})).unwrap();
    let st = s.world_state().unwrap();
    let sheet = st.bodies.iter().find(|b| !b.body.is_mesh() && !super::super::inspect::encloses_volume(&b.body)).unwrap().name.clone();
    let scan = scan_name(&s);
    let r = s.execute(COMMAND, &json!({"mesh": scan, "body": sheet})).unwrap();
    assert_eq!(r["measured"]["signed"], false, "{r}");
}

/// #36509: "A gap in coverage must never count as missing material". The triangle covers 4 mm² of
/// the box's 700 mm²; the way back, from the box to the scan, has distances there alone. A point
/// past the scan's rim counts only where it leans less than a tenth: under 0.12 mm out from a rim
/// 0.25 mm away, along 9.7 mm of it.
#[test]
fn the_way_back_leaves_out_what_was_not_scanned() {
    let mut s = box_and_scan(TRIANGLE);
    let plain = show(&mut s, json!({})).unwrap();
    assert!(plain["measured"].get("reverse").is_none(), "only when asked for");
    let r = show(&mut s, json!({"reverse": true})).unwrap();
    let forward = |r: &Value| {
        let mut m = r["measured"].clone();
        m.as_object_mut().unwrap().remove("reverse");
        m
    };
    assert_eq!(forward(&r), forward(&plain), "the scan's own distances do not change");
    let back = &r["measured"]["reverse"];
    let f = |key: &str| back[key].as_f64().unwrap_or(f64::NAN);
    assert!((f("area_mm2") - 700.0).abs() < 1.0, "{back}");
    assert!((3.5..=5.6).contains(&f("scanned_area_mm2")), "{back}");
    assert!((f("scanned_area_mm2") + f("not_scanned_area_mm2") - f("area_mm2")).abs() < 1e-6, "{back}");
    assert!((0.2..=0.2751).contains(&f("max_abs_mm")), "no distance reaches across the gap: {back}");
    assert_eq!(back["points"].as_u64().unwrap(), ["measured", "failed", "not_scanned"].iter().map(|k| back[*k].as_u64().unwrap()).sum::<u64>());
    let wide = show(&mut s, json!({"reverse": true, "tolerance": 20})).unwrap();
    assert_eq!(wide["measured"]["reverse"]["not_scanned"], back["not_scanned"], "a wide tolerance does not cover the gap");
    let command = s.execute("pointcloud.deviation", &json!({"mesh": scan_name(&s), "body": "Box", "reverse": true})).unwrap();
    assert_eq!(command["reverse"], *back);
}

/// A plate 20 x 10 mm and `height` thick, its base centred at the origin, and a scan of its whole
/// top at the height `at`.
fn plate_and_scan(height: f64, at: f64) -> Session {
    let mut s = box_and_scan(&format!("v -10 -5 {at}\nv 10 -5 {at}\nv 10 5 {at}\nv -10 5 {at}\nf 1 2 3\nf 1 3 4\n"));
    s.execute("solid.remove", &json!({"bodies": ["Box"]})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": height, "corner": [-10, -5, 0], "operation": "new", "body_name": "Box"}))
        .unwrap();
    s
}

/// The heights and the area of what the way back counts as scanned, and the largest distance.
fn scanned(s: &mut Session) -> (Vec<f64>, f64, f64) {
    let r = show(s, json!({"reverse": true})).unwrap();
    let back = &r["measured"]["reverse"];
    assert_eq!(back["failed"], 0, "{back}");
    let map = s.scan_deviation_kept().unwrap();
    let on = map.reverse.as_ref().unwrap().points.iter().filter(|p| p.to_scan.as_ref().is_some_and(|t| t.opposite));
    let mut heights: Vec<f64> = on.filter(|p| p.area > 0.0).map(|p| (p.point.z * 1e6).round() / 1e6).collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup();
    (heights, back["scanned_area_mm2"].as_f64().unwrap(), back["max_abs_mm"].as_f64().unwrap())
}

/// #36509: a scan of a thin plate's top says nothing of its bottom and walls, though it is about as
/// near to them: 5 mm above a plate 0.4 mm thick, the bottom is 5.4 mm away. The top's own
/// distance, however large, is told.
#[test]
fn the_far_side_of_a_thin_plate_is_not_scanned() {
    for (height, at) in [(0.4, 5.4), (0.4, 0.5), (0.4, 0.4), (0.4, 0.25), (0.4, 0.21), (5.0, 65.0)] {
        let (heights, area, largest) = scanned(&mut plate_and_scan(height, at));
        assert_eq!(heights, [height], "scanned {at}");
        // A scan `deep` in the plate lies nearer to a wall than to the top along the top's rim: as far
        // in as the wall is more than a tenth nearer. The points are 0.15 mm apart, so the rim of
        // 60 mm can take half a row more or less.
        let deep = (height - at).max(0.0);
        let rim = 2.0 * deep / 1.1;
        let (expected, off) = ((20.0 - rim) * (10.0 - rim), if deep > 0.0 { 4.5 } else { 1.0 });
        assert!((area - expected).abs() < off, "the top's {expected} mm2: {area} (scanned {at})");
        assert!((largest - (at - height).abs()).abs() < 1e-6, "{largest} (scanned {at})");
    }
    // As deep as half the plate the scan is of one side or the other, never of both. Its rim lies on
    // the walls there.
    let (heights, ..) = scanned(&mut plate_and_scan(0.4, 0.2));
    assert!(heights.contains(&0.4) != heights.contains(&0.0), "{heights:?}");
}

/// #36509: nor is the floor of a slot scanned through the lid over it: 12 mm above the lid it is
/// 12.8 mm away, and faces the scan.
#[test]
fn a_face_behind_another_one_is_not_scanned() {
    let mut s = plate_and_scan(1.2, 13.2);
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 0.4, "corner": [-5, -5, 0.4], "operation": "cut", "targets": ["Box"]}))
        .unwrap();
    assert_eq!(s.world_state().unwrap().body("Box").unwrap().body.face_count(), 10, "slotted");
    let (heights, area, largest) = scanned(&mut s);
    assert_eq!(heights, [1.2]);
    assert!((area - 200.0).abs() < 1.0 && (largest - 12.0).abs() < 1e-6, "{area} {largest}");
}

/// #36509: See Through on the body measured to sets its own opacity while a map makes it
/// see-through, and takes it away again.
#[test]
fn see_through_is_the_users_while_a_map_is_on() {
    let mut s = box_and_scan(TRIANGLE);
    show(&mut s, json!({})).unwrap();
    let p = json!({"bodies": ["Box"]});
    s.execute("browser.see_through", &p).unwrap();
    assert_eq!(s.visibility.opacity.body("Box"), 40);
    show(&mut s, json!({"clear": true})).unwrap();
    assert!(close(s.display_opacity("Box"), 0.4), "still see-through once the map is off");
    show(&mut s, json!({})).unwrap();
    s.execute("browser.see_through", &p).unwrap();
    show(&mut s, json!({"clear": true})).unwrap();
    assert!(close(s.display_opacity("Box"), 1.0));
}

/// #36509: a picture drawn right after a body moved ends its colours where the distances measured
/// for it do. The box 1 mm higher: 1.25 mm is the largest.
#[test]
fn a_picture_fits_the_colours_to_what_it_shows() {
    let mut s = box_and_scan(TRIANGLE);
    show(&mut s, json!({})).unwrap();
    s.execute("solid.move", &json!({"bodies": ["Box"], "translate": [0, 0, 1]})).unwrap();
    let cam = crate::view::home_camera(&s).unwrap();
    let end = |s: &Session| match crate::view::scene(s, &cam).unwrap().analysis.unwrap().mode {
        solidcraft_viewport::AnalysisMode::Deviation { end, .. } => end,
        other => panic!("{other:?}"),
    };
    let first = end(&s);
    assert!((first - 1.25).abs() < 1e-6, "{first}");
    assert_eq!(first, end(&s), "the same a second time");
}

/// #36509: a vertex left out by the sampling, and one that could not be measured, are told apart
/// from each other and from a measured one.
#[test]
fn left_out_and_failed_vertices_are_not_coloured_as_measured() {
    let mut s = box_and_scan(TRIANGLE);
    let r = show(&mut s, json!({"max_samples": 2})).unwrap();
    assert_eq!((r["measured"]["sample_step"].as_u64(), r["measured"]["sampled"].as_u64()), (Some(2), Some(2)));
    let map = s.scan_deviation_kept().unwrap();
    assert_eq!(map.gaps(), [true, false]);
    assert_eq!(map.values.iter().filter(|v| **v <= solidcraft_viewport::NOT_SAMPLED).count(), 1);
    assert_eq!(map.vertices.iter().filter(|v| **v == ScanVertex::Skipped).count(), 1);
    assert_eq!(map.vertices.iter().filter(|v| matches!(v, ScanVertex::Measured { .. })).count(), 2);
}

/// #36509: the value at the vertex nearest the pointer, with the body's closest point. A ray that
/// misses the scan reads nothing, and a vertex left out says so.
#[test]
fn a_probe_reads_the_nearest_vertex_and_the_closest_point() {
    let mut s = box_and_scan(TRIANGLE);
    show(&mut s, json!({})).unwrap();
    let map = s.scan_deviation_kept().unwrap();
    let down = |x: f64, y: f64| map.probe(Vec3::new(x, y, 50.0), Vec3::new(0.0, 0.0, -1.0));
    for (x, y, z) in [(-2.0, -1.0, 4.75), (0.0, 1.0, 5.0), (2.0, -1.0, 5.25)] {
        // Just inside the corner, toward the middle of the triangle.
        let (at, vertex) = down(0.9 * x, 0.9 * y - 0.03).unwrap();
        assert!((at - Vec3::new(x, y, z)).length() < 1e-9, "{at:?}");
        let ScanVertex::Measured { distance, closest } = vertex else { panic!("{vertex:?}") };
        assert!(close(distance, z - 5.0) && (closest - Vec3::new(x, y, 5.0)).length() < 1e-9, "{vertex:?}");
    }
    assert_eq!(down(5.0, 0.0), None);
}

/// #36509: once either body changes or moves, its measurement is not shown any more; back where it
/// was measured, it is again.
#[test]
fn a_change_of_either_body_discards_the_measurement() {
    let mut s = box_and_scan(TRIANGLE);
    show(&mut s, json!({})).unwrap();
    let name = scan_name(&s);
    // An edit of something else leaves it.
    s.execute("solid.box", &json!({"length": 3, "width": 3, "height": 3, "corner": [40, 0, 0], "operation": "new", "body_name": "Other"})).unwrap();
    assert!(s.scan_deviation_kept().is_some());
    // The body: 1 mm higher.
    s.execute("solid.move", &json!({"bodies": ["Box"], "translate": [0, 0, 1]})).unwrap();
    assert!(s.scan_deviation_kept().is_none(), "the body moved");
    assert!(s.scan_deviation_end().is_none() && matches!(s.scan_deviation_standing(), Some(ScanStanding::Measuring)));
    let map = s.scan_deviation_on(&name).expect("measured again off the window's thread");
    assert!(map.mesh.positions.iter().zip(map.values.iter()).all(|(p, v)| (f64::from(*v) - (p.z - 6.0)).abs() < 1e-6));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(drawn(&s).iter().all(|(z, v)| (f64::from(*v) - (z - 5.0)).abs() < 1e-6), "as first measured");
    // The scan: 1 mm higher.
    let occurrence = s.doc.occurrences.last().unwrap().id;
    s.execute("occurrence.ground", &json!({"occurrence": occurrence, "grounded": false})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence": occurrence, "translate": [0, 0, 1]})).unwrap();
    assert!(s.scan_deviation_kept().is_none(), "the scan moved");
    let map = s.scan_deviation_on(&name).unwrap();
    assert!(map.mesh.positions.iter().zip(map.values.iter()).all(|(p, v)| (f64::from(*v) - (p.z - 5.0)).abs() < 1e-6 && p.z > 5.7));
    // Gone: the map says so and draws nothing.
    s.execute("solid.remove", &json!({"bodies": ["Box"]})).unwrap();
    assert!(s.scan_deviation_kept().is_none());
    assert!(matches!(s.scan_deviation_standing(), Some(ScanStanding::Failed(why)) if why.contains("Box")));
}

/// #36509: a measuring stopped keeps nothing, and is not taken up again until it is asked for.
#[test]
fn a_stopped_measuring_leaves_no_result() {
    let mut s = box_and_scan(TRIANGLE);
    let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
    progress.cancel();
    let stopped = solidcraft_doc::progress::watch(progress, || show(&mut s, json!({"reverse": true})));
    assert!(matches!(stopped, Err(crate::EngineError::Cancelled(_))), "{stopped:?}");
    assert!(s.analysis.is_none() && s.scan_deviation_kept().is_none(), "a stopped call leaves the view as it was");

    show(&mut s, json!({})).unwrap();
    s.execute("solid.move", &json!({"bodies": ["Box"], "translate": [0, 0, 1]})).unwrap();
    let job = s.start_scan_deviation_job().expect("measures the moved body");
    assert!(job.wanted(&s) && job.steps().1 == 3);
    // Asked for again meanwhile, also with another tolerance, it goes on: a script that waits for it
    // would never see it measured otherwise. Asked for something else, it is not wanted any more.
    std::thread::scope(|on| {
        on.spawn(|| {
            crate::mark_window_thread();
            assert_eq!(show(&mut s, json!({"tolerance": 0.2})).unwrap()["tolerance_mm"], json!(0.2));
            assert!(job.wanted(&s));
            show(&mut s, json!({"reverse": true})).unwrap();
            assert!(!job.wanted(&s));
            assert_eq!(s.start_scan_deviation_job().unwrap().steps().1, 3 + super::REVERSE_POINTS, "the way back counts too");
            show(&mut s, json!({})).unwrap();
        });
    });
    while !job.finished() {
        std::thread::yield_now();
    }
    assert!(s.scan_deviation_kept().is_some() && s.start_scan_deviation_job().is_none(), "nothing left to measure");
    // Undone while it measures: the job measures bodies that are gone.
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!job.wanted(&s));
}

/// #36509: a stop that arrives when all is measured and nothing kept yet still wins; one after that
/// says it is too late, and the map stays.
#[test]
fn a_stop_and_the_result_exclude_one_another() {
    let mut s = box_and_scan(TRIANGLE);
    show(&mut s, json!({})).unwrap();
    s.execute("solid.move", &json!({"bodies": ["Box"], "translate": [0, 0, 1]})).unwrap();
    for stop in [true, false] {
        let ask = s.scan_ask().unwrap().clone();
        let (measured, wait) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (st, what) = (s.world_state().unwrap(), ask.what.clone());
        let of = s.scan_stands(&what).unwrap();
        let job = super::ScanDeviationJob::start(ask, of, 3, s.scan_map.clone(), move |done| {
            let map = super::measure(&st, &what, done);
            measured.send(()).unwrap();
            let _ = held.recv();
            map
        })
        .unwrap();
        wait.recv().unwrap();
        if stop {
            assert!(job.cancel(true));
        }
        drop(release);
        while !job.finished() {
            std::thread::yield_now();
        }
        assert_eq!(s.scan_deviation_kept().is_some(), !stop);
        assert_eq!(matches!(s.scan_deviation_standing(), Some(ScanStanding::Stopped)), stop);
        assert_eq!(job.cancel(true), stop, "too late once it is kept");
        show(&mut s, json!({})).unwrap();
        if stop {
            s.execute("solid.move", &json!({"bodies": ["Box"], "translate": [0, 0, 1]})).unwrap();
        }
    }
    assert!(s.scan_deviation_kept().is_some());
}
