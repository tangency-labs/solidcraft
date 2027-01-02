use cad_geom::det::DetMath;
use std::time::Duration;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn regions(r: &Value) -> Vec<Value> {
    r["regions"].as_array().cloned().unwrap_or_default()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn close(got: f64, want: f64, rel: f64) -> bool {
    (got - want).abs() <= rel * want.abs()
}

/// A 40 x 30 x 10 box `A` and its copy `A (2)`, in the same place.
fn two_boxes() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 0], "copy": true}));
    s
}

#[test]
fn a_box_and_its_copy_are_identical() {
    let mut s = two_boxes();
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    assert_eq!(r["identical"], true, "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert!(regions(&r).is_empty());
    assert!(f(&r["deviation"]["max_mm"]) < 1e-9, "{}", r["deviation"]);
    assert_eq!(f(&r["difference"]["volume_mm3"]), 0.0);
    assert!(close(f(&r["a"]["volume_mm3"]), 12_000.0, 1e-9));
    assert!(r["verdict"].as_str().unwrap_or_default().starts_with("identical within 0.01 mm"), "{}", r["verdict"]);
    // Without names: the design's only two bodies. Comparing changes nothing.
    let before = s.doc.clone();
    let r = run(&mut s, "inspect.compare", json!({}));
    assert_eq!(r["identical"], true);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
}

#[test]
fn a_pocket_is_material_only_the_plain_box_has() {
    // b has a 10 x 8 x 0.5 pocket in its top: 40 mm³ that only a has.
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 10, "width": 8, "height": 0.5, "corner": [10, 10, 9.5], "operation": "cut", "targets": ["A (2)"]}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!(g["side"], "only_in_a");
    assert_eq!(g["material_of"], "A");
    // Measured exactly, on the cut a − b: the pocket's own volume, box and centre.
    assert_eq!(g["measured_by"], "boolean", "{g}");
    assert!(close(f(&g["volume_mm3"]), 40.0, 1e-9), "{g}");
    assert!((f(&g["max_deviation_mm"]) - 0.5).abs() < 1e-6, "{g}");
    let (lo, hi) = (&g["bbox"]["min"], &g["bbox"]["max"]);
    for (k, (want_lo, want_hi)) in [(10.0, 20.0), (10.0, 18.0), (9.5, 10.0)].into_iter().enumerate() {
        assert!((f(&lo[k]) - want_lo).abs() < 1e-6 && (f(&hi[k]) - want_hi).abs() < 1e-6, "{g}");
    }
    let c = &g["center"];
    assert!((f(&c[0]) - 15.0).abs() < 1e-9 && (f(&c[1]) - 14.0).abs() < 1e-9 && (f(&c[2]) - 9.75).abs() < 1e-9, "{g}");
    // The pocket's floor and walls, and a's top.
    assert_eq!(g["faces_b"].as_array().map(Vec::len), Some(5), "{g}");
    assert_eq!(g["faces_a"].as_array().map(Vec::len), Some(1), "{g}");
    assert!(close(f(&r["difference"]["volume_mm3"]), -40.0, 1e-6), "{}", r["difference"]);
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), 40.0, 1e-9));
    assert_eq!(r["only_in_b"]["regions"], 0);
    // The other way round, the same material is only in b.
    let r = run(&mut s, "inspect.compare", json!({"a": "A (2)", "b": "A"}));
    assert_eq!(regions(&r).len(), 1);
    assert_eq!(regions(&r)[0]["side"], "only_in_b");
    assert_eq!(regions(&r)[0]["material_of"], "A");
}

#[test]
fn a_boss_is_material_only_the_box_with_it_has() {
    // b has a 6 x 5 x 2 boss on its top: 60 mm³ that only b has.
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 6, "width": 5, "height": 2, "corner": [5, 5, 10], "operation": "join", "targets": ["A (2)"]}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)", "color": true}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    assert_eq!(rs[0]["side"], "only_in_b");
    assert!(close(f(&rs[0]["volume_mm3"]), 60.0, 1e-9), "{}", rs[0]);
    assert!((f(&rs[0]["max_deviation_mm"]) - 2.0).abs() < 1e-6);
    assert!(close(f(&r["difference"]["volume_mm3"]), 60.0, 1e-6));
    // Coloured green: the boss's top and four sides, all of them beyond the tolerance; not a's top,
    // of which only the boss's footprint is. One undo step.
    assert_eq!(r["colored_faces"], 5, "{r}");
    let green = |s: &Session, body: &str| s.doc.appearances.faces.iter().filter(|x| x.body == body && x.look.color == [0x2f, 0x9e, 0x44]).count();
    assert_eq!((green(&s, "A (2)"), green(&s, "A")), (5, 0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.appearances.faces.len(), 0);
    // Own colours.
    let r = run(&mut s, "inspect.compare", json!({"color": {"only_in_b": "#0000ff"}}));
    assert_eq!(r["colored_faces"], 5);
    assert_eq!(s.doc.appearances.faces.iter().filter(|x| x.look.color == [0, 0, 255]).count(), 5);
}

#[test]
fn a_taller_box_has_a_slab_only_it_has() {
    // b is 5 mm taller on the same footprint: b − a is the slab z 20..25, 40 x 30 x 5 = 6000 mm³
    // at (20, 15, 22.5), sharing four side faces and the bottom with a. Exact, from the cut.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 25, "body_name": "B"}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "B"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!((g["side"].as_str(), g["measured_by"].as_str()), (Some("only_in_b"), Some("boolean")), "{g}");
    assert!(close(f(&g["volume_mm3"]), 6000.0, 1e-9), "{g}");
    let c = &g["center"];
    assert!((f(&c[0]) - 20.0).abs() < 1e-9 && (f(&c[1]) - 15.0).abs() < 1e-9 && (f(&c[2]) - 22.5).abs() < 1e-9, "{g}");
    assert!((f(&g["bbox"]["min"][2]) - 20.0).abs() < 1e-6 && (f(&g["bbox"]["max"][2]) - 25.0).abs() < 1e-6, "{g}");
    assert!(close(f(&r["only_in_b"]["volume_mm3"]), 6000.0, 1e-9), "{r}");
    assert_eq!(f(&r["only_in_a"]["volume_mm3"]), 0.0);
    assert_eq!(r["warnings"], json!([]), "{r}");
}

/// A 100 x 60 sheet-metal plate with a 20 mm flange along y = 0 and a 5 mm hole at (x, 40).
fn bracket(s: &mut Session, name: &str, x: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} base")}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": format!("{name} base"), "body_name": name}));
    run(s, "sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": 20, "body": name}));
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name} hole")}));
    run(s, "sketch.circle.center", json!({"center": [x, 40], "diameter": 5}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": format!("{name} hole"), "through_all": true, "operation": "cut", "targets": [name]}));
}

#[test]
fn a_hole_moved_2_mm_leaves_two_crescents() {
    let mut s = Session::default();
    bracket(&mut s, "Before", 50.0);
    bracket(&mut s, "After", 52.0);
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    // Each is a disk of 2.5 mm radius less its overlap with the other, centres 2 mm apart, through
    // the 2.5 mm sheet: (π r² − 2 r² acos(d / 2r) + (d / 2) √(4 r² − d²)) · t.
    let (rr, d, t) = (2.5f64, 2.0f64, 2.5);
    let crescent = (std::f64::consts::PI * rr * rr - 2.0 * rr * rr * (d / (2.0 * rr)).det_acos() + d / 2.0 * (4.0 * rr * rr - d * d).sqrt()) * t;
    assert!((crescent - 24.316_34).abs() < 1e-4);
    for g in &rs {
        assert_eq!(g["measured_by"], "boolean", "{g}");
        assert!(close(f(&g["volume_mm3"]), crescent, 1e-6), "{g}");
        let c = &g["center"];
        assert!((f(&c[1]) - 40.0).abs() < 1e-6 && (f(&c[2]) - 1.25).abs() < 1e-6, "{g}");
        // Material only Before has is where After's hole is (beyond x = 51), and the reverse.
        match g["side"].as_str() {
            Some("only_in_a") => assert!(f(&c[0]) > 51.5, "{g}"),
            Some("only_in_b") => assert!(f(&c[0]) < 50.5, "{g}"),
            _ => panic!("{g}"),
        }
    }
    assert_ne!(rs[0]["side"], rs[1]["side"]);
    assert!(f(&r["difference"]["volume_mm3"]).abs() < 1e-3, "{}", r["difference"]);
    // Coloured: the hole walls, not the plate's faces, of which only the crescents deviate.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After", "color": true}));
    let n = r["colored_faces"].as_u64().unwrap_or(0) as usize;
    assert!((2..=8).contains(&n), "{r}");
    let looks = &s.doc.appearances.faces;
    assert_eq!(looks.len(), n);
    for l in looks {
        assert!(((l.point.x - 51.0).det_powi(2) + (l.point.y - 40.0).det_powi(2)).sqrt() < 4.0, "{:?}", l.point);
    }
}

#[test]
fn a_part_and_its_step_round_trips_are_identical() {
    // Curved faces too: a hole and a rounded edge.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 10, "base": [20, 15, 0], "operation": "cut", "targets": ["Part"]}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 3}));
    let dir = std::env::temp_dir().join(format!("solidcraft-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.step");
    run(&mut s, "file.export", json!({"path": path, "bodies": ["Part"]}));
    let mut inserted = Vec::new();
    for _ in 0..2 {
        let r = run(&mut s, "file.insert_step", json!({"path": path}));
        inserted.push(r["created_bodies"][0].as_str().unwrap().to_string());
    }
    let _ = std::fs::remove_dir_all(&dir);
    for (a, b) in [("Part", inserted[0].as_str()), (inserted[0].as_str(), inserted[1].as_str())] {
        let r = run(&mut s, "inspect.compare", json!({"a": a, "b": b}));
        assert_eq!(r["identical"], true, "{a} vs {b}: {r}");
        assert!(f(&r["deviation"]["max_mm"]) < 0.005, "{a} vs {b}: {}", r["deviation"]);
        assert!(f(&r["difference"]["volume_mm3"]).abs() < 0.05, "{a} vs {b}: {}", r["difference"]);
    }
}

/// A wall 40 high of a cylinder of radius 2500, read from STEP: its left side stands upright at
/// y = 0.04 up to z = 10, leans over to y = -0.04 at z = 20 and steps out to y = -3, its right
/// side stands at y = 3. Read across in one strip, the line its points lie on runs at y = 0:
/// beside the upright side (0.04 off the wall) up to z = 15, where it crosses the leaning side.
/// The points below that crossing are no points of the wall: the body is identical to itself,
/// however fine the tolerance. Moved by 0.1, it is not.
#[test]
fn a_curved_wall_read_beside_its_upright_side_is_identical_to_itself() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 5000, "height": 40, "base": [0, 0, 0], "axis": "Z", "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Outline"}));
    let outline = json!([[0.04, 0], [3, 0], [3, 40], [-3, 40], [-3, 20], [-0.04, 20], [0.04, 10]]);
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Outline", "start_offset": 2495, "distance": 10, "operation": "intersect", "targets": ["Wall"]}));
    let dir = std::env::temp_dir().join(format!("solidcraft-compare-wall-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("wall.step");
    run(&mut s, "file.export", json!({"path": path, "bodies": ["Wall"]}));
    let mut inserted = Vec::new();
    for _ in 0..2 {
        let r = run(&mut s, "file.insert_step", json!({"path": path}));
        inserted.push(r["created_bodies"][0].as_str().unwrap().to_string());
    }
    let _ = std::fs::remove_dir_all(&dir);
    let compare = json!({"a": inserted[0], "b": inserted[1], "tolerance": 0.01, "spacing": 8});
    let r = run(&mut s, "inspect.compare", compare.clone());
    assert_eq!(r["identical"], true, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) < 1e-6, "{}", r["deviation"]);

    run(&mut s, "solid.move", json!({"bodies": [inserted[1]], "translate": [0.1, 0, 0]}));
    let r = run(&mut s, "inspect.compare", compare);
    assert_eq!(r["identical"], false, "{r}");
    assert!(close(f(&r["deviation"]["max_mm"]), 0.1, 1e-3), "{}", r["deviation"]);
}

/// With a body that encloses no volume (an open tube of four walls) the exact cut can't be made:
/// every region says so and gives no volume or centre, never an estimate, while the deviation,
/// which needs no cut, is still measured.
#[test]
fn a_region_the_cut_cannot_measure_has_no_volume_and_says_why() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Square", "distance": "10 mm", "name": "Tube", "body_name": "Tube"}));
    let r = run(&mut s, "inspect.compare", json!({"a": "Block", "b": "Tube"}));
    assert!(f(&r["deviation"]["max_mm"]).is_finite(), "{r}");
    let rs = regions(&r);
    assert!(!rs.is_empty(), "the tube lacks the block's top and bottom: {r}");
    for g in &rs {
        assert_eq!(g["measured_by"], "not measured", "{g}");
        assert!(g["volume_mm3"].is_null() && g["center"].is_null(), "{g}");
        assert!(g["not_measured"].as_str().is_some_and(|w| w.contains("encloses no volume")), "{g}");
    }
    assert!(r["only_in_a"]["volume_mm3"].is_null(), "{r}");
    assert!(r["verdict"].as_str().is_some_and(|v| v.contains("volume not measured")), "{r}");
}

#[test]
fn bad_parameters_are_refused() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "C"}));
    for p in [
        json!({}),
        json!({"a": "A"}),
        json!({"a": "A", "b": "A"}),
        json!({"a": "A", "b": "nope"}),
        json!({"a": "A", "b": 3}),
        json!({"a": "A", "b": "C", "tolerance": 0}),
        json!({"a": "A", "b": "C", "tolerance": -1}),
        json!({"a": "A", "b": "C", "tolerance": "a lot"}),
        json!({"a": "A", "b": "C", "tolerance": 1e300}),
        json!({"a": "A", "b": "C", "spacing": 0}),
        json!({"a": "A", "b": "C", "max_regions": 0}),
        json!({"a": "A", "b": "C", "max_points": 10}),
        json!({"a": "A", "b": "C", "color": "blue"}),
        json!({"a": "A", "b": "C", "color": {"only_in_a": "#12345"}}),
    ] {
        assert!(s.execute("inspect.compare", &p).is_err(), "{p}");
    }
    // Two selected bodies are the pair.
    s.selection = vec![crate::Sel::Body { name: "A".into() }, crate::Sel::Body { name: "C".into() }];
    let r = run(&mut s, "inspect.compare", json!({}));
    assert_eq!(r["a"]["name"], "A");
    assert_eq!(r["b"]["name"], "C");
    assert_eq!(r["only_in_a"]["regions"], 1, "{r}");
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), 12_000.0 - 125.0, 1e-9), "{r}");
    assert!(r["verdict"].as_str().unwrap_or_default().starts_with("1 region differs by more than 0.01 mm"), "{}", r["verdict"]);
}

/// The volume of each crescent [`bracket`]s with holes 2 mm apart leave (as
/// `a_hole_moved_2_mm_leaves_two_crescents` works it out).
fn crescent() -> f64 {
    let (rr, d, t) = (2.5f64, 2.0f64, 2.5);
    (std::f64::consts::PI * rr * rr - 2.0 * rr * rr * (d / (2.0 * rr)).det_acos() + d / 2.0 * (4.0 * rr * rr - d * d).sqrt()) * t
}

/// Two brackets whose holes are 2 mm apart: one region only in each.
fn moved_hole() -> Session {
    let mut s = Session::default();
    bracket(&mut s, "Before", 50.0);
    bracket(&mut s, "After", 52.0);
    s
}

/// #22140 / #24537: a cut that runs past its work budget (two sweeps of one path a tenth of a
/// millimetre apart kept the kernel busy for minutes, then often failed) is stopped and falls back
/// to the volume estimated along lines (`measured_by: "sampled"`). The other side's cut,
/// within its budget, still measures its own exactly (`measured_by: "boolean"`). A budget of one
/// check stops a cut at its first, the same on every machine, so the test needs no slow geometry.
#[test]
fn a_cut_past_its_work_budget_falls_back_to_sampled_volume() {
    let mut s = moved_hole();
    let r = super::with_cut_budgets([Some(1), None], || run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"})));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) > 0.5, "{}", r["deviation"]);
    for g in &rs {
        assert!(f(&g["max_deviation_mm"]) > 0.01 && f(&g["area_mm2"]) > 0.0, "{g}");
        match g["side"].as_str() {
            Some("only_in_a") => {
                assert_eq!(g["measured_by"], "sampled", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 0.05), "{g}");
                assert!(g["center"].is_array() && g["not_measured"].is_null(), "{g}");
                let c = &g["center"];
                assert!(f(&c[0]) > 51.5 && (f(&c[1]) - 40.0).abs() < 0.2 && (f(&c[2]) - 1.25).abs() < 0.2, "{g}");
            }
            Some("only_in_b") => {
                assert_eq!(g["measured_by"], "boolean", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 1e-6), "{g}");
            }
            _ => panic!("{g}"),
        }
    }
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), crescent(), 0.05), "{r}");
    assert!(close(f(&r["only_in_b"]["volume_mm3"]), crescent(), 1e-6), "{r}");
    let warned = |r: &Value, what: &str| r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains(what))));
    assert!(warned(&r, "the cut a − b was stopped at its work budget"), "{r}");
    assert!(warned(&r, "estimated by sampling"), "{r}");
    assert!(!warned(&r, "the cut b − a"), "{r}");
    assert!(r["verdict"].as_str().is_some_and(|v| v.contains("(sampled)")), "{r}");

    // Both cuts stopped: every region listed, both measured via sampled fallback.
    let r = super::with_cut_budgets([Some(1), Some(1)], || run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"})));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(rs.iter().all(|g| g["measured_by"] == "sampled" && close(f(&g["volume_mm3"]), crescent(), 0.05)), "{r}");
    assert!(warned(&r, "the cut a − b was stopped") && warned(&r, "the cut b − a was stopped"), "{r}");

    // The stopped cuts left the bodies and the kernel as they were: with the budgets it has, the
    // same comparison measures both crescents exactly.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    for g in &rs {
        assert_eq!(g["measured_by"], "boolean", "{g}");
        assert!(close(f(&g["volume_mm3"]), crescent(), 1e-6), "{g}");
    }
    assert!(!warned(&r, "the cut"), "{r}");
}

/// A cut whose work is cancelled stops and says so, not that it could not be made or ran out of
/// budget: the token over the design's work (the design closed, its job cancelled), or the watch
/// over an agent's request. Not stopped, the same cut is made again; with too small a budget, it
/// is stopped there.
#[test]
fn a_cancelled_cut_says_so_and_the_bodies_cut_again() {
    let s = moved_hole();
    let st = match s.world_state() {
        Ok(st) => st,
        Err(e) => panic!("{e}"),
    };
    let (Some(a), Some(b)) = (st.body("Before"), st.body("After")) else { panic!("the brackets are missing") };
    let (a, b) = (&a.body, &b.body);
    let budget = super::CutLimits { checks: super::cut_budget(a, b), time: super::CUT_TIME_LIMIT };
    assert!(budget.checks >= super::CUT_BUDGET_BASE);

    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let r = stop.within(|| super::cut_pieces(a, b, budget));
    assert!(matches!(r, Err(super::CutFailure::Cancelled)), "{r:?}");

    struct Cancelled;
    impl solidcraft_kernel::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let r = solidcraft_kernel::watch::watching(std::sync::Arc::new(Cancelled), || super::cut_pieces(a, b, budget));
    assert!(matches!(r, Err(super::CutFailure::Cancelled)), "{r:?}");

    let r = super::cut_pieces(a, b, super::CutLimits { checks: 1, ..budget });
    assert!(matches!(r, Err(super::CutFailure::OverBudget(1))), "{r:?}");

    if cfg!(not(target_arch = "wasm32")) {
        let r = super::cut_pieces(a, b, super::CutLimits { time: Duration::ZERO, ..budget });
        assert!(matches!(r, Err(super::CutFailure::OverTime(t)) if t.is_zero()), "{r:?}");
    }

    let pieces = match super::cut_pieces(a, b, budget) {
        Ok(p) => p,
        Err(e) => panic!("{e:?}"),
    };
    let volume: f64 = pieces.iter().map(|p| p.volume).sum();
    assert!(close(volume, crescent(), 1e-6), "{pieces:?}");
}

/// A cut past its time limit is stopped and says after how long; its regions fall back to
/// sampled volumes (`measured_by: "sampled"`), while the comparison still warns that the exact
/// cut was stopped. A zero limit stops each cut before it starts, so the test waits for no clock.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_cut_past_its_time_limit_falls_back_to_sampled_volume() {
    let mut s = moved_hole();
    let r = super::with_cut_time_limit(Duration::ZERO, || run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"})));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) > 0.5, "{}", r["deviation"]);
    for g in &rs {
        assert_eq!(g["measured_by"], "sampled", "{g}");
        assert!(close(f(&g["volume_mm3"]), crescent(), 0.05), "{g}");
        assert!(g["center"].is_array() && g["not_measured"].is_null() && f(&g["max_deviation_mm"]) > 0.01, "{g}");
    }
    let warnings = r["warnings"].as_array().map_or(0, |w| {
        w.iter().filter(|w| w.as_str().is_some_and(|w| w.contains("was stopped after 0 s") && w.contains("estimated by sampling"))).count()
    });
    assert_eq!(warnings, 2, "{r}");
    // The default limit leaves the same cuts to measure both crescents.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After"}));
    assert!(regions(&r).iter().all(|g| g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent(), 1e-6)), "{r}");
}

/// The timer that bounds a cut stops the work under it once its time has passed, and ends with
/// the work: work that finishes first is neither stopped nor kept waiting for the limit.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_cut_timer_stops_late_work_and_ends_with_quick_work() {
    let started = std::time::Instant::now();
    let (answer, late) = super::within_time(Duration::from_secs(30), || 7);
    assert_eq!((answer, late), (7, false));
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    // Work that checks for a stop, as the kernel does, until stopped (or 20 s, a failure).
    let (stopped, late) = super::within_time(Duration::from_millis(20), || {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    });
    assert!(stopped && late);
}

/// `measure_regions: false` makes no cut: the regions and deviations are given, every region's
/// volume is not measured because it was not asked for, and that is no warning.
#[test]
fn regions_not_asked_for_are_not_measured() {
    let mut s = moved_hole();
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After", "measure_regions": false}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) > 0.5, "{}", r["deviation"]);
    for g in &rs {
        assert_eq!(g["measured_by"], "not measured", "{g}");
        assert!(g["volume_mm3"].is_null() && g["center"].is_null() && f(&g["max_deviation_mm"]) > 0.01, "{g}");
        assert!(g["not_measured"].as_str().is_some_and(|w| w.starts_with("not asked (measure_regions: false)")), "{g}");
    }
    assert!(r["only_in_a"]["volume_mm3"].is_null() && r["only_in_b"]["volume_mm3"].is_null(), "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| !w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("not asked")))), "{r}");
    // true, the default, measures them.
    let r = run(&mut s, "inspect.compare", json!({"a": "Before", "b": "After", "measure_regions": true}));
    assert!(regions(&r).iter().all(|g| g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent(), 1e-6)), "{r}");
}

/// #22140: when a boolean cut fails (e.g. `certified_vertex_gaps`), closed bodies fall back to
/// the sampled mesh-containment volume (`measured_by: "sampled"`) with a warning instead of
/// returning `volume_mm3: null`, while any succeeding side still uses exact `boolean` volumes and
/// normal comparisons remain unaffected.
#[test]
fn a_failed_cut_falls_back_to_sampled_volume() {
    let mut s = two_boxes();
    run(&mut s, "solid.box", json!({"length": 10, "width": 8, "height": 0.5, "corner": [10, 10, 9.5], "operation": "cut", "targets": ["A (2)"]}));
    let r = super::with_cut_failures(
        [Some("SMLib boolean: boolean::topology_intersector::p1::certified_vertex_gaps: imprinting on a face failed"), None],
        || run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"})),
    );
    let schema = crate::schema::output_schema_for::<crate::schema::compare::Comparison>();
    let schema = schema.as_value();
    assert!(crate::schema::tests::conforms(schema, schema, &r), "{r} doesn't match {schema}");
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!(g["side"], "only_in_a", "{g}");
    assert_eq!(g["measured_by"], "sampled", "{g}");
    assert!(g["not_measured"].is_null(), "{g}");
    assert!(close(f(&g["volume_mm3"]), 40.0, 0.05), "{g}");
    let c = &g["center"];
    assert!((f(&c[0]) - 15.0).abs() < 0.2 && (f(&c[1]) - 14.0).abs() < 0.2 && (f(&c[2]) - 9.75).abs() < 0.1, "{g}");
    assert!(close(f(&r["only_in_a"]["volume_mm3"]), 40.0, 0.05), "{r}");
    assert!(
        r["warnings"].as_array().is_some_and(|w| w
            .iter()
            .any(|w| w.as_str().is_some_and(|w| w.contains("certified_vertex_gaps") && w.contains("estimated by sampling")))),
        "{r}"
    );
    assert!(r["verdict"].as_str().is_some_and(|v| v.contains("(sampled)") && v.contains("1 warning")), "{r}");

    // One side fails, the other succeeds: mixed `sampled` and `boolean` in one comparison.
    let mut m = moved_hole();
    let r = super::with_cut_failures([Some("certified_vertex_gaps"), None], || run(&mut m, "inspect.compare", json!({"a": "Before", "b": "After"})));
    assert!(crate::schema::tests::conforms(schema, schema, &r), "{r} doesn't match {schema}");
    for g in &regions(&r) {
        match g["side"].as_str() {
            Some("only_in_a") => {
                assert_eq!(g["measured_by"], "sampled", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 0.05), "{g}");
            }
            Some("only_in_b") => {
                assert_eq!(g["measured_by"], "boolean", "{g}");
                assert!(close(f(&g["volume_mm3"]), crescent(), 1e-6), "{g}");
            }
            _ => panic!("{g}"),
        }
    }
    // Without a forced failure, exact B-rep behavior is preserved.
    let r = run(&mut m, "inspect.compare", json!({"a": "Before", "b": "After"}));
    assert!(regions(&r).iter().all(|g| g["measured_by"] == "boolean" && close(f(&g["volume_mm3"]), crescent(), 1e-6)), "{r}");
}

/// A cancelled cut stays `Unmeasured` (never falling back to `Sampled`).
#[test]
fn a_cancelled_cut_does_not_fall_back_to_sampled() {
    let s = moved_hole();
    let st = match s.world_state() {
        Ok(st) => st,
        Err(e) => panic!("{e}"),
    };
    let (Some(a), Some(b)) = (st.body("Before"), st.body("After")) else { panic!("the brackets are missing") };
    let mesh_tol = solidcraft_kernel::MeshTolerance::chord(0.0025);
    let mesh_a = a.body.mesh(&mesh_tol).unwrap();
    let mesh_b = b.body.mesh(&mesh_tol).unwrap();
    let c =
        solidcraft_geom::compare::compare(&mesh_a, &mesh_b, &solidcraft_geom::compare::CompareOptions::default(), &solidcraft_geom::compare::serial);
    assert_eq!(c.regions.len(), 2, "{:?}", c.regions);
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let asked = std::cell::Cell::new(0);
    let (measures, notes) = stop.within(|| {
        super::exact_regions(&a.body, &b.body, &c, c.spacing.max(0.01), &|_| {
            asked.set(asked.get() + 1);
            None
        })
    });
    assert_eq!(asked.get(), 0, "a cancelled cut asked for a sampled volume");
    assert_eq!(measures.len(), 2);
    assert!(measures.iter().all(|m| matches!(m, super::RegionMeasure::Unmeasured)), "{measures:?}");
    assert_eq!(notes.iter().filter(|n| n.contains("was cancelled: its regions' volumes are not measured")).count(), 2, "{notes:?}");
}

/// A rod 5 m long and 1 mm across, compared with its copy at the finest tolerance (0.001 mm): a
/// closed body every face of which meshes, so nothing makes its measures less certain and there
/// is no warning. The rod's volume is π r² h = π × 0.5² × 5000 mm³; its faces are the wall and
/// the two ends, its edges the two rims and the wall's seam, its vertices one on each rim. The
/// kernel meshes no finer than a millionth of a body's size, so the rod's triangles lie further
/// from its wall than the quarter of the tolerance asked for (0.00025 mm): a sum of their volume
/// (3901.653 mm³) fell 25.3 mm³ short of the rod's, more than chord × area (3.93 mm³), and the
/// comparison called the rod open.
#[test]
fn a_closed_rod_compared_at_the_finest_tolerance_has_no_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 5000, "axis": "Z", "body_name": "Rod"}));
    run(&mut s, "solid.move", json!({"bodies": ["Rod"], "translate": [0, 0, 0], "copy": true}));
    let r = run(&mut s, "inspect.compare", json!({"a": "Rod", "b": "Rod (2)", "tolerance": 0.001}));
    for side in ["a", "b"] {
        let m = &r[side];
        assert_eq!(m["closed"], true, "{m}");
        assert_eq!((m["faces"].as_i64(), m["edges"].as_i64(), m["vertices"].as_i64()), (Some(3), Some(3), Some(2)), "{m}");
        assert!(close(f(&m["volume_mm3"]), std::f64::consts::PI * 0.25 * 5000.0, 1e-9), "{m}");
    }
    assert_eq!(r["identical"], true, "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
}

/// The rod of `a_closed_rod_compared_at_the_finest_tolerance_has_no_warning` and its copy turned
/// 7.5° about the rod's own axis are the same solid: the turn maps the wall (a cylinder about
/// that axis) and both ends (discs centred on it) onto themselves, so every point of either
/// surface lies on the other, at distance 0, and the comparison at the finest tolerance
/// (0.001 mm) finds no region. Two meshes of the rod say otherwise: the kernel meshes no finer
/// than a millionth of the rod's size (5 µm, against the 0.25 µm asked for), and with the copy's
/// triangles turned against the rod's, a corner of one lies up to the sagitta of the wall's
/// polygon (a few µm, more than the tolerance) outside the other's flat triangles.
#[test]
fn a_rod_and_its_copy_turned_about_its_own_axis_are_identical() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 5000, "axis": "Z", "body_name": "Rod"}));
    run(&mut s, "solid.move", json!({"bodies": ["Rod"], "translate": [0, 0, 0], "copy": true}));
    run(&mut s, "solid.move", json!({"bodies": ["Rod (2)"], "axis": [0, 0, 1], "angle": "7.5 deg"}));
    let r = run(&mut s, "inspect.compare", json!({"a": "Rod", "b": "Rod (2)", "tolerance": 0.001}));
    assert!(regions(&r).is_empty(), "{r}");
    assert_eq!((r["only_in_a"]["regions"].as_i64(), r["only_in_b"]["regions"].as_i64()), (Some(0), Some(0)), "{r}");
    assert_eq!(r["identical"], true, "{r}");
    assert!(f(&r["deviation"]["max_mm"]) <= 0.001, "{}", r["deviation"]);
    assert!(f(&r["difference"]["volume_mm3"]).abs() <= 1e-9 * std::f64::consts::PI * 0.25 * 5000.0, "{}", r["difference"]);
}

/// A 10 mm cube and its copy moved 5000 mm along X share no material: each is a region of its
/// own, its volume 1000 mm³ from the cut (a − b is all of a), and every point of a cube's near
/// side lies 4990 mm from the other cube, every point of its far side 5000 mm, the largest
/// deviation. The other cube lies beyond the reach the kernel's batched distance search takes
/// (100 times a body's size, under 2000 mm for a 10 mm cube), so the unbounded closest-point
/// solve measures it.
#[test]
fn cubes_far_apart_are_each_a_region_of_their_own() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [5000, 0, 0], "copy": true}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 2, "{r}");
    for g in &rs {
        assert_eq!(g["measured_by"], "boolean", "{g}");
        assert!(close(f(&g["volume_mm3"]), 1000.0, 1e-9), "{g}");
    }
    assert_ne!(rs[0]["side"], rs[1]["side"]);
    assert!((f(&r["deviation"]["max_mm"]) - 5000.0).abs() < 1e-6, "{}", r["deviation"]);
    assert_eq!(r["identical"], false);
}

/// A 10 mm cube and its copy moved 0.008 mm along each axis differ by more than the default
/// tolerance (0.01 mm) only near their corners: a point of a face lies 0.008 mm from the other
/// cube's matching face, a point of an edge up to 0.008 √2 = 0.0113 mm from its matching edge, a
/// vertex 0.008 √3 = 0.01386 mm from its matching vertex. The comparison reads the faces' edges
/// and vertices too, so it finds the difference and its largest value at a vertex.
#[test]
fn a_cube_moved_a_hair_differs_at_its_edges_and_corners() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0.008, 0.008, 0.008], "copy": true}));
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    assert_eq!(r["identical"], false, "{r}");
    assert!(!regions(&r).is_empty(), "{r}");
    let corner = 0.008 * 3f64.sqrt();
    assert!((f(&r["deviation"]["max_mm"]) - corner).abs() < 1e-9, "{}", r["deviation"]);
}

/// A body some faces of which the comparison could not read (the kernel could not open, cut or
/// evaluate them) is read without them: a warning names it and how many faces, in words for one.
/// The two boxes' faces are all read, at 0.5 mm: each face a × b in ⌈a / 0.5⌉ × ⌈b / 0.5⌉
/// pieces, the 40, 30 and 10 mm sides in 80, 60 and 20 (one more each where the side's length on
/// the surface rounds up), so 2 (80·60 + 80·20 + 60·20) = 15 200 to 2 (81·61 + 81·21 + 61·21) =
/// 15 846 points with an area; and each face's four edges at twice its larger count plus one
/// points each, 4 (161 + 161 + 121) · 2 = 3 544 to 4 (163 + 163 + 123) · 2 = 3 592 points of its
/// trims: 18 744 to 19 438 points of each box, and no warning.
#[test]
fn faces_the_comparison_could_not_read_make_a_warning() {
    let mut s = two_boxes();
    let r = run(&mut s, "inspect.compare", json!({"a": "A", "b": "A (2)"}));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let points = (r["sampling"]["points_a"].as_i64(), r["sampling"]["points_b"].as_i64());
    assert!(points.0 == points.1 && points.0.is_some_and(|n| (18_744..=19_438).contains(&n)), "{r}");
    assert_eq!(f(&r["sampling"]["spacing_mm"]), 0.5, "{r}");
    let faces = |faces: usize| super::Gaps { faces, points: 0 };
    assert!(super::warnings([("A", faces(0)), ("A (2)", faces(0))], 0).is_empty());
    assert_eq!(
        super::warnings([("A", faces(1)), ("A (2)", faces(2))], 0),
        [
            "`A`: one of its faces could not be read, so the comparison reads its surface without them and the regions near them are unreliable",
            "`A (2)`: 2 of its faces could not be read, so the comparison reads its surface without them and the regions near them are unreliable",
        ]
    );
    assert_eq!(super::warnings([("A", faces(0)), ("A (2)", faces(3))], 0).len(), 1);
}

/// Points the kernel could not measure, and deviating points whose side it could not tell, are
/// said in a warning each. A comparison that left deviating points out of its regions is not
/// "identical" though it has no region: the surfaces do lie further apart than the tolerance there.
/// Nor is one with points it could not measure, which may lie as far apart.
#[test]
fn points_left_out_are_said_and_a_deviation_in_no_region_is_not_identical() {
    let w = super::warnings([("A", super::Gaps { faces: 0, points: 3 }), ("B", super::Gaps::default())], 4);
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].starts_with("`A`: ") && w[0].contains("could not be measured at 3 point(s)"), "{w:?}");
    assert!(w[1].contains("further apart than the tolerance at 4 point(s)"), "{w:?}");
    let same = solidcraft_geom::compare::Comparison::default();
    let none = [super::Gaps::default(); 2];
    assert!(super::is_identical(&same, none));
    assert!(!super::is_identical(&same, [none[0], super::Gaps { faces: 0, points: 1 }]));
    // A face that could not be read, of both bodies or of one: no point lies there to deviate.
    let unread = super::Gaps { faces: 1, points: 0 };
    assert!(!super::is_identical(&same, [unread; 2]));
    assert!(!super::is_identical(&same, [unread, none[1]]));
    assert!(!super::is_identical(&solidcraft_geom::compare::Comparison { unplaced: 1, ..same.clone() }, none));
    assert!(!super::is_identical(&solidcraft_geom::compare::Comparison { unlisted: 1, ..same }, none));
}

/// Insert `stl` (an ASCII STL file's text) as a mesh body; its name.
fn insert_stl(s: &mut Session, tag: &str, stl: &str) -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-compare-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("scan.stl");
    std::fs::write(&path, stl).unwrap();
    run(s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 1, "{names:?}");
    names.into_iter().next().unwrap_or_default()
}

/// A box from the origin to `size` as an ASCII STL, its bottom given as triangles of its own.
fn box_stl(size: [f64; 3], bottom: &[[[f64; 3]; 3]]) -> String {
    let [x, y, z] = size;
    let quad = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| [[a, b, c], [a, c, d]];
    let sides = [
        quad([0.0, 0.0, z], [x, 0.0, z], [x, y, z], [0.0, y, z]),
        quad([0.0, 0.0, 0.0], [x, 0.0, 0.0], [x, 0.0, z], [0.0, 0.0, z]),
        quad([x, 0.0, 0.0], [x, y, 0.0], [x, y, z], [x, 0.0, z]),
        quad([x, y, 0.0], [0.0, y, 0.0], [0.0, y, z], [x, y, z]),
        quad([0.0, y, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, z], [0.0, y, z]),
    ];
    let mut out = String::from("solid scan\n");
    for t in sides.iter().flatten().chain(bottom) {
        out += "facet normal 0 0 0\nouter loop\n";
        for [px, py, pz] in t {
            out += &format!("vertex {px} {py} {pz}\n");
        }
        out += "endloop\nendfacet\n";
    }
    out + "endsolid scan\n"
}

/// A mesh body (a scan) against the solid it was made from: the kernel cuts no mesh body, so the
/// region's volume is estimated along lines, from where they cross the solid's exact faces and
/// the mesh's own triangles. The mesh is a 40 × 30 × 12 mm box, the solid the same box 10 high:
/// one region only the mesh has, 2 mm deep at most, of 40 × 30 × 2 = 2400 mm³ (its lines are about
/// a sixtieth of its sides apart, so the estimate is a few percent off at most).
#[test]
fn a_mesh_body_against_a_solid_has_its_volume_estimated() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Part"}));
    let bottom = [[[0.0, 0.0, 0.0], [0.0, 30.0, 0.0], [40.0, 30.0, 0.0]], [[0.0, 0.0, 0.0], [40.0, 30.0, 0.0], [40.0, 0.0, 0.0]]];
    let scan = insert_stl(&mut s, "closed-scan", &box_stl([40.0, 30.0, 12.0], &bottom));
    let r = run(&mut s, "inspect.compare", json!({"a": "Part", "b": scan}));
    let rs = regions(&r);
    assert_eq!(rs.len(), 1, "{r}");
    let g = &rs[0];
    assert_eq!((g["side"].as_str(), g["measured_by"].as_str()), (Some("only_in_b"), Some("sampled")), "{g}");
    assert!(close(f(&g["volume_mm3"]), 2400.0, 0.05), "{g}");
    let c = &g["center"];
    assert!((f(&c[0]) - 20.0).abs() < 0.5 && (f(&c[1]) - 15.0).abs() < 0.5 && (f(&c[2]) - 11.0).abs() < 0.01, "{g}");
    assert!((f(&g["max_deviation_mm"]) - 2.0).abs() < 1e-9, "{g}");
}

/// A scan with a gap still has an inside: the solid's faces under the scan's extra material lie in
/// it, so only the scan has material there. The scan is a 10 × 10 × 12 mm box whose bottom lacks
/// the corner triangle with 0.015 mm sides (all of the gap is within the tolerance, 0.01 mm, of its
/// longest side, so the gap itself is no region), the solid the same box 10 high. Its top lies up
/// to 2 mm from the scan. The scan encloses no volume, so none is measured.
#[test]
fn the_material_of_a_scan_with_a_gap_is_on_the_scans_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Part"}));
    let (p, q) = ([0.015, 0.0, 0.0], [0.0, 0.015, 0.0]);
    let (b, c, d) = ([10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]);
    let scan = insert_stl(&mut s, "open-scan", &box_stl([10.0, 10.0, 12.0], &[[p, c, b], [p, q, c], [q, d, c]]));
    let r = run(&mut s, "inspect.compare", json!({"a": "Part", "b": scan}));
    let rs = regions(&r);
    assert!(!rs.is_empty(), "{r}");
    for g in &rs {
        assert_eq!(g["side"], "only_in_b", "{g}");
        assert!(g["not_measured"].as_str().is_some_and(|w| w.contains("encloses no volume")), "{g}");
    }
    assert!((f(&r["deviation"]["max_mm"]) - 2.0).abs() < 1e-9, "{}", r["deviation"]);
}

#[test]
fn inspect_compare_stops_when_cancelled() {
    let mut s = moved_hole();
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let err = stop.within(|| s.execute("inspect.compare", &json!({"a": "Before", "b": "After"}))).unwrap_err();
    assert!(matches!(err, crate::EngineError::Cancelled(_)), "{err:?}");
}
