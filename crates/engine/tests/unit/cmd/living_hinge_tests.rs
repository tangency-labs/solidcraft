use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn volume(s: &Session) -> f64 {
    let st = s.model.state();
    st.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum()
}

/// A 120 x 80 x 3 plate, `Wall`, with a sketch on its top face of the band x 40 to 80.
fn wall() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 3, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [80, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

fn hinge(s: &mut Session, extra: Value) -> Result<Value, crate::EngineError> {
    let mut p = json!({"sketch": "HingeArea", "slot_length": 20, "bridge": 3, "row_spacing": 1.5, "angle": "90 deg", "name": "CornerHinge"});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    s.execute("solid.living_hinge", &p)
}

#[test]
fn a_living_hinge_cuts_slots_out_of_the_plate() {
    let mut s = wall();
    let before = volume(&s);
    let reply = hinge(&mut s, json!({"targets": ["Wall"]})).unwrap();
    assert_eq!(reply["name"], "CornerHinge", "{reply}");
    let after = volume(&s);
    assert!(after < before - 1.0, "{before} -> {after}");
    let id = reply["feature"].as_u64().unwrap();
    let st = s.model.state();
    let report = st.living_hinge_report(id).expect("a report");
    assert!(report.slots > 0 && report.rows > 0, "{report:?}");
    // The volume removed is the slots' open area through the 3 mm plate.
    assert!((before - after - 3.0 * report.open_area).abs() < 1e-3, "{before} {after} {report:?}");
    // The reply carries the same numbers.
    assert_eq!(reply["slots"].as_u64(), Some(report.slots as u64), "{reply}");
    assert_eq!(reply["open_area_mm2"].as_f64(), Some(report.open_area), "{reply}");
}

#[test]
fn a_living_hinge_refuses_what_cannot_be_cut() {
    let mut s = wall();
    for (extra, words) in [
        (json!({"slot_length": 0.1}), "slot_length"),
        (json!({"row_spacing": 0.2}), "row_spacing"),
        (json!({"bridge": 0}), "bridge"),
        (json!({"slot_width": 0}), "slot_width"),
        (json!({"margin": -1}), "margin"),
        (json!({"clip": "around"}), "clip"),
    ] {
        let e = hinge(&mut s, extra.clone()).expect_err(&extra.to_string()).to_string();
        assert!(e.contains(words), "{extra}: {e}");
    }
}

#[test]
fn a_living_hinge_follows_its_parameters() {
    let mut s = wall();
    run(&mut s, "parameters.add", json!({"name": "slot", "expression": "20 mm"}));
    hinge(&mut s, json!({"slot_length": "slot"})).unwrap();
    let first = volume(&s);
    run(&mut s, "parameters.change", json!({"name": "slot", "expression": "10 mm"}));
    assert!((volume(&s) - first).abs() > 1e-3, "the volume did not change");
}

/// The hinge is one feature that follows its area's sketch and its plate (#17484): with the area
/// made narrower, and then the plate, the slots are cut again for what is there, and nothing of
/// the old slots is left.
#[test]
fn a_living_hinge_follows_its_sketch_and_its_plate() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "area", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "plate", "expression": "80 mm"}));
    run(&mut s, "solid.box", json!({"length": 120, "width": "plate", "height": 3, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 80]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": r["corners"]["bottom_left"], "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["bottom"]], "value": "area"}));
    run(&mut s, "sketch.dimension", json!({"entities": [r["sides"]["left"]], "value": 80}));
    run(&mut s, "sketch.finish", json!({}));
    let id = hinge(&mut s, json!({})).unwrap()["feature"].as_u64().unwrap();
    // The slots' open area, checked against the volume they take out of a plate `width` wide: all
    // that is missing from the plate is the slots cut now.
    let open_area = |s: &Session, width: f64| {
        let st = s.model.state();
        let report = st.living_hinge_report(id).expect("a report");
        let removed = 120.0 * width * 3.0 - volume(s);
        assert!((removed - 3.0 * report.open_area).abs() < 1e-3, "{removed} is not the slots of {report:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "a feature fails");
        report.open_area
    };
    let wide = open_area(&s, 80.0);
    assert!(wide > 1.0, "{wide}");
    // The sketch: the area half as wide holds about half the slots, and the plate beside it is solid again.
    run(&mut s, "parameters.change", json!({"name": "area", "expression": "20 mm"}));
    let narrow = open_area(&s, 80.0);
    assert!(narrow > 0.3 * wide && narrow < 0.7 * wide, "{wide} -> {narrow}");
    // The plate: 60 mm wide under the same area, the slots are cut in what is left of it.
    run(&mut s, "parameters.change", json!({"name": "plate", "expression": "60 mm"}));
    let short = open_area(&s, 60.0);
    assert!(short > 0.5 * narrow && short < 0.95 * narrow, "{narrow} -> {short}");
}

#[test]
fn a_living_hinge_finds_its_plate_and_stores_it() {
    let mut s = wall();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new_body", "body_name": "Far"}));
    let reply = hinge(&mut s, json!({})).unwrap();
    assert_eq!(reply["changed_bodies"], json!(["Wall"]), "{reply}");
    let id = reply["feature"].as_u64().unwrap();
    let f = s.doc.features.iter().find(|f| f.id == id).unwrap();
    let solidcraft_doc::FeatureKind::LivingHinge { targets, .. } = &f.kind else { panic!("{f:?}") };
    assert_eq!(targets.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Wall"]);
}

#[test]
fn a_living_hinge_refuses_no_plate_or_several() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 3, "body_name": "Wall"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10, "name": "HingeArea"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [80, 80]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = hinge(&mut s, json!({})).unwrap_err().to_string();
    assert!(e.contains("no plate has a flat face in the sketch's plane"), "{e}");

    let mut s = wall();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 3, "corner": [0, 80, 0], "operation": "new_body", "body_name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "Both"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 10], "p1": [80, 150]}));
    run(&mut s, "sketch.finish", json!({}));
    let e = hinge(&mut s, json!({"sketch": "Both"})).unwrap_err().to_string();
    assert!(e.contains("the area lies over") && e.contains("Wall") && e.contains("Other"), "{e}");
}

#[test]
fn a_living_hinge_warns_when_its_slots_are_no_longer_than_its_bridges() {
    let base = wall();
    crate::run_parallel(2, |i| {
        let mut s = base.scratch();
        if i == 0 {
            let reply = hinge(&mut s, json!({"bridge": 20})).unwrap();
            assert!(reply["warning"].as_str().is_some_and(|w| w.contains("no longer than the bridges")), "{reply}");
        } else {
            let reply = hinge(&mut s, json!({})).unwrap();
            assert!(!reply["warning"].as_str().is_some_and(|w| w.contains("no longer than the bridges")), "{reply}");
        }
    });
}

/// The agent run of design 3.6, exactly.
#[test]
fn the_agent_example_cuts_what_the_design_says() {
    let mut s = wall();
    let reply = hinge(&mut s, json!({})).unwrap();
    assert_eq!(reply["bodies"], json!(["Wall"]), "{reply}");
    for (k, v) in [("slots", 95), ("rows", 27), ("whole", 67), ("shortened", 0), ("run_out", 28), ("left_out", 26)] {
        assert_eq!(reply[k].as_u64(), Some(v), "{k}: {reply}");
    }
    assert!((reply["band_width_mm"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{reply}");
    assert!((reply["open_area_mm2"].as_f64().unwrap() - 354.104690).abs() < 1e-5, "{reply}");
    assert!((volume(&s) - 27737.685930).abs() < 1e-5, "{}", volume(&s));
}

/// With no angle the slots run along the area's longer side, across the way the plate bends, as
/// the dialog's Bend axis does: the 40 x 80 band cuts exactly as with angle 90 deg and stores it; an
/// area wider than tall keeps the slots along X.
#[test]
fn with_no_angle_the_slots_run_along_the_areas_longer_side() {
    let angle_of = |s: &Session, id: u64| {
        let f = s.doc.features.iter().find(|f| f.id == id).unwrap();
        let solidcraft_doc::FeatureKind::LivingHinge { angle, .. } = &f.kind else { panic!("{f:?}") };
        angle.clone()
    };
    crate::run_parallel(2, |i| {
        if i == 0 {
            let mut s = wall();
            let reply = hinge(&mut s, json!({"angle": null})).unwrap();
            assert_eq!(angle_of(&s, reply["feature"].as_u64().unwrap()), Some(solidcraft_doc::Expr::new("90 deg")));
            assert_eq!(reply["slots"].as_u64(), Some(95), "{reply}");
            assert!((reply["band_width_mm"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{reply}");
            assert!((volume(&s) - 27737.685930).abs() < 1e-5, "{}", volume(&s));
        } else {
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 3, "body_name": "Wall"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 20], "p1": [120, 60]}));
            run(&mut s, "sketch.finish", json!({}));
            let reply = hinge(&mut s, json!({"angle": null})).unwrap();
            assert_eq!(angle_of(&s, reply["feature"].as_u64().unwrap()), None);
            assert!((reply["band_width_mm"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{reply}");
        }
    });
}

/// A hinge bends only where every row is cut through to the plate's edge: Whole and Shorten,
/// which stop the slots short of it, warn; Run out does not, and neither does an area inside the
/// plate, where nothing runs out.
#[test]
fn slots_stopped_short_of_the_plates_edge_warn() {
    let short = |r: &Value| r["warning"].as_str().is_some_and(|w| w.contains("stop short of the plate's edge"));
    let base = wall();
    crate::run_parallel(4, |i| match i {
        0 => {
            let mut s = base.scratch();
            let reply = hinge(&mut s, json!({"clip": "whole"})).unwrap();
            assert!(short(&reply), "whole: {reply}");
        }
        1 => {
            let mut s = base.scratch();
            let reply = hinge(&mut s, json!({"clip": "shorten"})).unwrap();
            assert!(short(&reply), "shorten: {reply}");
        }
        2 => {
            let mut s = base.scratch();
            let reply = hinge(&mut s, json!({"clip": "run_out"})).unwrap();
            assert!(!short(&reply), "{reply}");
        }
        _ => {
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 3, "body_name": "Wall"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 10], "p1": [80, 70]}));
            run(&mut s, "sketch.finish", json!({}));
            let reply = hinge(&mut s, json!({"clip": "whole"})).unwrap();
            assert!(!short(&reply), "{reply}");
        }
    });
}

/// Slots shorter than the bridges are still cut (design 6.9), with the warning of design 3.1.
#[test]
fn slots_shorter_than_the_bridges_are_cut_with_a_warning() {
    let mut s = wall();
    let before = volume(&s);
    let reply = hinge(&mut s, json!({"slot_length": 10, "bridge": 12, "row_spacing": 3})).unwrap();
    assert!(reply["slots"].as_u64().is_some_and(|n| n > 0), "{reply}");
    assert!(reply["whole"].as_u64().is_some_and(|n| n > 0), "{reply}");
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("no longer than the bridges")), "{reply}");
    assert!(volume(&s) < before - 1.0, "{before} -> {}", volume(&s));
}

/// Cuts a hinge over whole 3 mm plates of 40 x 60, 60 x 60 and 100 x 60 and prints what it took.
/// Run by hand, on a quiet machine: `cargo test --profile ci -p solidcraft-engine living_hinge_speed -- --ignored --nocapture`.
#[test]
#[ignore = "timing: run by hand"]
fn living_hinge_speed() {
    for length in [40.0, 60.0, 100.0] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": length, "width": 60, "height": 3, "body_name": "Wall"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [length, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        let t = std::time::Instant::now();
        let r = hinge(&mut s, json!({})).unwrap_or_else(|e| panic!("{length} x 60: {e}"));
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "{length} x 60: {} slots in {} rows cut in {secs:.2} s; warning {:?}; feature ms {:?}",
            r["slots"], r["rows"], r["warning"], r["ms"]
        );
    }
}

/// Cuts the dialog's default hinge (slot 20, bridge 3, row spacing 1.5, across a 100 mm tall band)
/// over 3 mm plates of growing width, up to the cap of [`solidcraft_doc::MAX_CUT_SLOTS`] slots, and
/// then cuts four such hinges side by side into one plate, so the body ends with about four times
/// the cap: each line prints the slots and the command's time. One hinge over the cap is refused
/// before it cuts, so the stacked run shows what more slots in one body cost.
/// Run by hand, on a quiet machine: `cargo test --release -p solidcraft-engine --lib living_hinge_slot_count_speed -- --ignored --nocapture`.
/// `LIVING_HINGE_SPEED=w,...` (band widths in mm) picks other single hinges.
#[test]
#[ignore = "timing: run by hand"]
fn living_hinge_slot_count_speed() {
    let spec = std::env::var("LIVING_HINGE_SPEED").unwrap_or_else(|_| "30,40,55,70".into());
    for w in spec.split(',').map(|w| w.trim().parse::<f64>().unwrap_or_else(|_| panic!("LIVING_HINGE_SPEED wants widths, got {w:?}"))) {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": w + 20.0, "width": 100, "height": 3, "body_name": "Wall"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "HingeArea"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [10.0 + w, 100]}));
        run(&mut s, "sketch.finish", json!({}));
        let t = std::time::Instant::now();
        let r = hinge(&mut s, json!({"slot_width": 0.2}));
        let secs = t.elapsed().as_secs_f64();
        match r {
            Ok(r) => eprintln!("single {w} x 100: {} slots cut in {secs:.2} s; feature ms {:?}", r["slots"], r["ms"]),
            Err(e) => eprintln!("single {w} x 100: refused in {secs:.2} s: {e}"),
        }
    }
    // Four bands of 70 x 100, 10 mm apart, in one 330 x 100 plate.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 330, "width": 100, "height": 3, "body_name": "Wall"}));
    let mut total = 0;
    for i in 0..4 {
        let x0 = 10.0 + 80.0 * f64::from(i);
        let name = format!("HingeArea{i}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x0, 0], "p1": [x0 + 70.0, 100]}));
        run(&mut s, "sketch.finish", json!({}));
        let t = std::time::Instant::now();
        let r = hinge(&mut s, json!({"sketch": name, "slot_width": 0.2, "name": format!("Hinge{i}"), "targets": ["Wall"]}))
            .unwrap_or_else(|e| panic!("stacked {i}: {e}"));
        let secs = t.elapsed().as_secs_f64();
        total += r["slots"].as_u64().unwrap_or(0);
        eprintln!("stacked hinge {i}: {} slots cut in {secs:.2} s ({total} slots in the body); feature ms {:?}", r["slots"], r["ms"]);
    }
}

#[test]
fn timeline_inspect_reports_what_the_hinge_counted() {
    let mut s = wall();
    let reply = hinge(&mut s, json!({"targets": ["Wall"]})).unwrap();
    let inspected = run(&mut s, "timeline.inspect", json!({"feature": "CornerHinge"}));
    let report = inspected["report"].as_object().unwrap_or_else(|| panic!("no report: {inspected}"));
    assert_eq!(report.len(), 10, "{inspected}");
    for (k, v) in report {
        assert_eq!(&reply[k], v, "{k}: {inspected} vs {reply}");
    }
    // A feature that keeps no report has no `report` key.
    let first = s.doc.features[0].id;
    let plate = run(&mut s, "timeline.inspect", json!({"feature": first}));
    assert!(plate.get("report").is_none(), "{plate}");
}

/// CodeRabbit, 3 Dec: the default plate is looked for inside the feature's scope. `Wall` and
/// `Other` both lie under the area `Both`, which is ambiguous; naming `Other` as the participant
/// leaves one plate, and the hinge is stored with it.
#[test]
fn the_default_plate_is_found_among_the_participants() {
    let mut s = wall();
    run(&mut s, "solid.box", json!({"length": 120, "width": 80, "height": 3, "corner": [0, 80, 0], "operation": "new_body", "body_name": "Other"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3, "name": "Both"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 10], "p1": [80, 150]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = hinge(&mut s, json!({"sketch": "Both", "participants": ["Other"]})).unwrap();
    assert_eq!(reply["changed_bodies"], json!(["Other"]), "{reply}");
    let id = reply["feature"].as_u64().unwrap();
    let f = s.doc.features.iter().find(|f| f.id == id).unwrap();
    let solidcraft_doc::FeatureKind::LivingHinge { targets, .. } = &f.kind else { panic!("{f:?}") };
    assert_eq!(targets.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Other"]);
}
