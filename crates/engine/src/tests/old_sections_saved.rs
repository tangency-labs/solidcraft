use super::*;

/// Sections (`Intersect` of a body) saved by 0.68.0, which fitted lines and circles to the cut
/// display mesh, and by 0.73.0, which cuts the exact faces (#40999). The offsets and profiles built
/// on them follow the curves they were made from, whichever of the two these are.
///
/// The rod is 100 long and leans 5 degrees; the sketch cuts it across. Its section by 0.68.0 is one
/// circle of radius 4.007489692 for a rod of radius 4, and in proportion for another rod.
const FITTED: f64 = 4.007_489_692_181_863 / 4.0;

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The one body `Plate`, extruded from the sketch, has this volume and every feature builds.
fn plate_is(s: &mut Session, volume: f64, tolerance: f64, when: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    let bodies = run(s, "inspect.measure", json!({}));
    let plates: Vec<&Value> = bodies["bodies"].as_array().into_iter().flatten().filter(|b| b["name"] == "Plate").collect();
    assert_eq!(plates.len(), 1, "{when}: {bodies}");
    let got = plates[0]["volume_mm3"].as_f64().expect("a volume");
    assert!((got - volume).abs() < tolerance, "{when}: {got}, not {volume}");
}

/// The ids of the curves in the sketch that holds the section, as the design is evaluated now.
fn curve_ids(s: &Session) -> Vec<String> {
    let sketch = s.doc.features.iter().find(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { sketch, .. } if !sketch.links.is_empty()));
    let sketch = s.model.state().sketch(sketch.expect("the section's sketch").id).expect("evaluated").sketch.clone();
    sketch.curves.iter().map(|c| c.id.clone()).collect()
}

/// Opened and computed again, then opened and made `edit` as the first step, then saved, opened
/// and put back: the plate has the volume that belongs to the size each time, on the same curves.
fn follows(fixture: &str, saved: f64, edit: Value, back: Value, edited: f64, tolerance: f64) {
    let mut s = opened(fixture);
    let ids = curve_ids(&s);
    plate_is(&mut s, saved, tolerance, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    plate_is(&mut s, saved, tolerance, "computed again");
    assert_eq!(curve_ids(&s), ids, "computed again");

    let mut s = opened(fixture);
    run(&mut s, "timeline.edit", edit);
    plate_is(&mut s, edited, tolerance, "edited first");
    assert_eq!(curve_ids(&s), ids, "edited first");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved-again.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    plate_is(&mut s, edited, tolerance, "saved again");
    run(&mut s, "timeline.edit", back);
    plate_is(&mut s, saved, tolerance, "put back");
    assert_eq!(curve_ids(&s), ids, "put back");
}

fn rod(radius: &str) -> Value {
    json!({"feature": 1, "set": {"radius": radius}})
}

/// A 2 mm plate of the section's circle offset 1 outwards. 0.68.0 gives 226.901139 for the wider rod.
#[test]
fn an_offset_of_a_section_saved_by_0_68_0_follows_the_rod() {
    let plate = |radius: f64| 2.0 * std::f64::consts::PI * (radius * FITTED + 1.0) * (radius * FITTED + 1.0);
    follows("section-offset-0.68.0.sc", plate(4.0), rod("5"), rod("4"), plate(5.0), 1e-4);
}

/// A 2 mm ring of radius 15 whose hole is the section, picked by its curve. 0.68.0 gives
/// 1256.048246 for the wider rod.
#[test]
fn a_profile_of_a_section_saved_by_0_68_0_follows_the_rod() {
    let ring = |radius: f64| 2.0 * std::f64::consts::PI * (225.0 - radius * FITTED * radius * FITTED);
    follows("section-ring-0.68.0.sc", ring(4.0), rod("5"), rod("4"), ring(5.0), 1e-4);
}

/// The section of a lofted wing, 72 lines in 0.68.0, offset 1 outwards and extruded 2, then 3.
#[test]
fn an_offset_of_a_loft_section_saved_by_0_68_0_builds() {
    const AREA: f64 = 1_066.184_793_751 / 2.0;
    let height = |mm: &str| json!({"feature": 5, "set": {"extent": {"distance": mm}}});
    follows("section-loft-0.68.0.sc", 2.0 * AREA, height("3"), height("2"), 3.0 * AREA, 1e-4);
}

/// A rod cut along its axis was four exact lines in 0.68.0 already, and stays those: the plate is
/// their rectangle, 100 long, offset 1 outwards.
#[test]
fn a_section_0_68_0_cut_exactly_stays_as_it_was() {
    let plate = |radius: f64| 2.0 * (2.0 * radius + 2.0) * 102.0;
    follows("section-along-axis-0.68.0.sc", plate(4.0), rod("5"), rod("4"), plate(5.0), 1e-6);
}

/// The offset of the exact section, saved by 0.73.0: an ellipse in two splines, which it keeps.
/// The area inside the offset is the ellipse's, plus its length times 1, plus a circle of radius 1:
/// 157.559693 for a plate of 2, which the offset's spline fit meets within 1e-4.
#[test]
fn an_offset_of_a_section_saved_by_0_73_0_keeps_its_splines() {
    let (a, b) = (4.0 / 5f64.to_radians().det_cos(), 4.0);
    let steps = 4096;
    let turn = std::f64::consts::TAU / f64::from(steps);
    let length: f64 = (0..steps).map(|i| f64::from(i) * turn).map(|t| (a * t.det_sin()).det_hypot(b * t.det_cos())).sum::<f64>() * turn;
    let area = std::f64::consts::PI * a * b + length + std::f64::consts::PI;
    let height = |mm: &str| json!({"feature": 3, "set": {"extent": {"distance": mm}}});
    follows("section-splines-0.73.0.sc", 2.0 * area, height("3"), height("2"), 3.0 * area, 1e-4);
    let s = opened("section-splines-0.73.0.sc");
    assert_eq!(curve_ids(&s), ["s1", "s2", "s3"]);
    assert!(!s.doc.to_json().contains("\"section\""), "an exact section needs no mark");
}

/// How the design's one section link is read, by what the design stores.
fn reading(s: &Session) -> solidcraft_sketch::SectionReading {
    let links = s.doc.features.iter().filter_map(feature_sketch).flat_map(|sketch| &sketch.links);
    links.map(|link| link.section).next().expect("the section's link")
}

/// The first design opened and saved by 0.73.0, which kept its circle and lost the plate: it builds,
/// also when the rod is made wider as the first step. The rod as it was saved says that the circle
/// is an old one; that is stored without an unsaved change, and Undo leaves none.
#[test]
fn an_offset_0_73_0_lost_and_saved_again_builds() {
    use solidcraft_sketch::SectionReading;
    let plate = |radius: f64| 2.0 * std::f64::consts::PI * (radius * FITTED + 1.0) * (radius * FITTED + 1.0);
    let mut s = opened("section-offset-0.68.0-resaved-0.73.0.sc");
    run(&mut s, "timeline.compute_all", json!({}));
    plate_is(&mut s, plate(4.0), 1e-4, "computed again");

    let mut s = opened("section-offset-0.68.0-resaved-0.73.0.sc");
    assert_eq!(reading(&s), SectionReading::Unsettled);
    run(&mut s, "timeline.edit", rod("5"));
    assert_eq!(reading(&s), SectionReading::Sampled);
    plate_is(&mut s, plate(5.0), 1e-4, "edited first");
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.document_differs(), "the answer is no unsaved change");
}

/// An upright rod with its exact circle, saved by 0.73.0. The circle looks like one of 0.68.0's, but
/// tilted as the first step, or after the design was saved and opened, the rod gives its exact
/// ellipse: the plate is 2 times the area 16π / cos 5°, 100.914977, within the 1e-4 its splines meet
/// that by. 0.68.0's circle would give 100.907790.
#[test]
fn a_circle_saved_by_0_73_0_becomes_the_exact_ellipse_when_its_rod_is_tilted() {
    use solidcraft_sketch::SectionReading;
    let (sin, cos) = (5f64.to_radians().det_sin(), 5f64.to_radians().det_cos());
    let tilt = |s: &mut Session, when: &str| {
        run(s, "timeline.edit", json!({"feature": 1, "set": {"axis": [sin, 0.0, cos]}}));
        assert_eq!(reading(s), SectionReading::Exact, "{when}");
        plate_is(s, 32.0 * std::f64::consts::PI / cos, 1e-4, when);
        assert!(!curve_ids(s).contains(&"c1".to_string()), "{when}: {:?}", curve_ids(s));
    };
    let mut s = opened("section-upright-0.73.0.sc");
    plate_is(&mut s, 32.0 * std::f64::consts::PI, 1e-6, "as saved");
    assert_eq!(reading(&s), SectionReading::Unsettled);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved-again.sc");
    run(&mut s, "file.save", json!({"path": path}));
    tilt(&mut s, "tilted first");

    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    tilt(&mut s, "saved, opened and tilted");
}

/// A section made now is exact: a circle while the rod stands upright, and the ellipse once it
/// leans, not the circle of a section made before 0.69.0.
#[test]
fn a_section_made_now_follows_the_exact_rod() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 100, "base": [0, 0, -50], "body_name": "Rod"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.intersect", json!({"refs": [{"body": "Rod"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "body_name": "Plate"}));
    assert_eq!(curve_ids(&s), ["c1"]);
    let (sin, cos) = (5f64.to_radians().det_sin(), 5f64.to_radians().det_cos());
    run(&mut s, "timeline.edit", json!({"feature": 1, "set": {"axis": [sin, 0.0, cos]}}));
    assert!(!curve_ids(&s).contains(&"c1".to_string()), "{:?}", curve_ids(&s));
    assert!(!s.doc.to_json().contains("\"section\""));
    plate_is(&mut s, 32.0 * std::f64::consts::PI / cos, 1e-4, "leaning");
}

/// Saved by 0.73.0 after the body was tilted by 5 degrees there, so the file still holds the circle
/// of before though the section is an ellipse now, or begun in 0.68.0 and extruded in 0.73.0 by the
/// ids of the exact section. No step names a curve only the old reading gives, so each opens as
/// 0.73.0 has it, and an extrude still takes an edit. The plates are 2 thick: 600 less the hole's
/// 16π / cos 5°, that region picked after the tilt, the cone's section `π h² t² / (cos² - sin² t²)^(3/2)`
/// (`t` = 3 / 40, `h` the height of its tip), and the loft's circle of radius 6 halfway.
#[test]
fn a_section_0_73_0_read_exactly_stays_exact() {
    use solidcraft_sketch::SectionReading;
    use std::f64::consts::PI;
    let (sin, cos) = (5f64.to_radians().det_sin(), 5f64.to_radians().det_cos());
    let hole = 600.0 - 16.0 * PI / cos;
    let (t, h) = (3.0 / 40.0, 80.0 * cos - 20.0);
    let cone = PI * h * h * t * t / (cos * cos - sin * sin * t * t).det_powf(1.5);
    for (fixture, area) in [
        ("section-hole-tilted-0.73.0.sc", hole),
        ("section-hole-tilted-then-picked-0.73.0.sc", hole),
        ("section-cone-tilted-0.73.0.sc", cone),
        ("section-loft-0.68.0-extruded-0.73.0.sc", 36.0 * PI),
    ] {
        let mut s = opened(fixture);
        plate_is(&mut s, 2.0 * area, 1e-3, fixture);
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("differently"), "{fixture}: {said}");
        run(&mut s, "timeline.compute_all", json!({}));
        plate_is(&mut s, 2.0 * area, 1e-3, fixture);
        let plate = s.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).expect("the plate").id;
        run(&mut s, "timeline.edit", json!({"feature": plate, "set": {"extent": {"distance": "3"}}}));
        assert_eq!(reading(&s), SectionReading::Exact, "{fixture}");
        plate_is(&mut s, 3.0 * area, 1.5e-3, fixture);
    }
}

/// Decision 201: a plate picked with a hole that 0.73.0 cut as two splines, and scx cuts as the one ellipse
/// they stand for, is found with that hole when it is computed again, and follows its thickness.
#[test]
fn a_region_picked_with_a_hole_of_two_splines_is_found_with_the_ellipse() {
    let hole = 600.0 - 16.0 * std::f64::consts::PI / 5f64.to_radians().det_cos();
    let mut s = opened("section-hole-tilted-then-picked-0.73.0.sc");
    run(&mut s, "timeline.compute_all", json!({}));
    let plate = s.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).expect("the plate").id;
    run(&mut s, "timeline.edit", json!({"feature": plate, "set": {"extent": {"distance": "3"}}}));
    let split = curve_ids(&s).iter().filter(|id| ["s1", "s2"].contains(&id.as_str())).count();
    assert_eq!(split, 0, "read again as one curve: {:?}", curve_ids(&s));
    plate_is(&mut s, 3.0 * hole, 1.5e-3, "3 thick");
}

/// An upright rod's circle that a second circle is equal to, or that another sketch projects, the
/// rod tilted by 5 degrees after that in 0.73.0. The plate of that circle, 20 in radius and 10 thick,
/// stayed whole there, so neither a constraint nor a projection says that the section is
/// an old one: nothing comes out differently, and the plate takes an edit.
#[test]
fn a_plate_beside_a_section_tilted_in_0_73_0_stays_whole() {
    for fixture in ["section-equal-circle-tilted-0.73.0.sc", "section-projected-tilted-0.73.0.sc"] {
        let mut s = opened(fixture);
        plate_is(&mut s, 4000.0 * std::f64::consts::PI, 1e-6, fixture);
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("differently"), "{fixture}: {said}");
        run(&mut s, "timeline.compute_all", json!({}));
        plate_is(&mut s, 4000.0 * std::f64::consts::PI, 1e-6, fixture);
        let plate = s.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).expect("the plate").id;
        run(&mut s, "timeline.edit", json!({"feature": plate, "set": {"extent": {"distance": "20"}}}));
        assert_eq!(reading(&s), solidcraft_sketch::SectionReading::Exact, "{fixture}");
        plate_is(&mut s, 8000.0 * std::f64::consts::PI, 1e-6, fixture);
    }
}

/// An upright rod's circle frozen in 0.73.0, the rod tilted here and the circle set to follow it
/// again: it is the exact ellipse, `400π / cos 5°`, not the circle of a section of 0.68.0.
#[test]
fn a_section_frozen_in_0_73_0_follows_exactly_once_resumed() {
    let (sin, cos) = (5f64.to_radians().det_sin(), 5f64.to_radians().det_cos());
    let mut s = opened("section-frozen-0.73.0.sc");
    run(&mut s, "timeline.edit", json!({"feature": 1, "set": {"axis": [sin, 0.0, cos]}}));
    assert_eq!(reading(&s), solidcraft_sketch::SectionReading::Exact);
    plate_is(&mut s, 4000.0 * std::f64::consts::PI, 1e-6, "still frozen");
    run(&mut s, "sketch.resume_link", json!({"sketch": "Sec", "entities": ["c1"]}));
    plate_is(&mut s, 4000.0 * std::f64::consts::PI / cos, 1e-2, "resumed");
}

/// A rod of radius 4 leaning 5 degrees, cut across. An old release drew it so that its section is 24
/// lines, corners on the exact ellipse, and the design offsets them 1 outwards into a plate 2 thick.
/// This build draws the rod another way, so its own fit gives none of those lines: the sketch keeps
/// the saved ones, which leave the ellipse by less than the display's tolerance (decision 242). The plate is the
/// polygon moved out side by side: its area, its length times 1, and a mitre at each corner. Made
/// a rod of radius 6, the saved lines are no section of it any more: the sketch says that they are
/// gone, and builds no plate of the old size.
#[test]
fn a_section_of_lines_this_build_does_not_draw_is_kept_while_it_is_the_section() {
    use solidcraft_math::det::DetMath;
    const SIDES: usize = 24;
    let (sin, cos) = (5f64.to_radians().det_sin(), 5f64.to_radians().det_cos());
    let corner = |i: usize| {
        let t = std::f64::consts::TAU * (i % SIDES) as f64 / SIDES as f64;
        [4.0 / cos * t.det_cos(), 4.0 * t.det_sin()]
    };
    let side = |i: usize| {
        let (a, b) = (corner(i), corner(i + 1));
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let length = x.det_hypot(y);
        ([x / length, y / length], length)
    };
    let (mut area, mut moved) = (0.0, Vec::new());
    for i in 0..SIDES {
        let (a, b) = (corner(i), corner(i + 1));
        let ((before, _), (after, length)) = (side(i + SIDES - 1), side(i));
        // The mitre of the two sides moved out by 1: half its two triangles is the tangent of half the turn.
        let half = (before[0] * after[1] - before[1] * after[0]) / (1.0 + before[0] * after[0] + before[1] * after[1]);
        area += (a[0] * b[1] - b[0] * a[1]) / 2.0 + length + half;
        moved.push([a[0] + after[1] - after[0] * half, a[1] - after[0] - after[1] * half]);
    }
    let (held, outside) = (|i: usize| format!("l{}", i % SIDES + 1), |i: usize| format!("l{}", i % SIDES + SIDES + 1));
    let point = |i: usize, pos: [f64; 2], link: bool| {
        let mut p = json!({"id": format!("p{i}"), "pos": pos, "fixed": link});
        if link {
            p["link"] = json!("j1");
        }
        p
    };
    let mut points = vec![json!({"id": "origin", "fixed": true, "pos": [0.0, 0.0]})];
    points.extend((0..SIDES).map(|i| point(i + 1, corner(i), true)));
    points.extend((0..SIDES).map(|i| point(i + SIDES + 1, moved[i], false)));
    let mut curves: Vec<Value> = (0..SIDES)
        .map(|i| json!({"id": held(i), "type": "line", "a": i + 1, "b": (i + 1) % SIDES + 1, "construction": true, "link": "j1"}))
        .collect();
    curves.extend(
        (0..SIDES).map(|i| json!({"id": outside(i), "type": "line", "a": i + SIDES + 1, "b": (i + 1) % SIDES + SIDES + 1, "construction": false})),
    );
    let mut constraints: Vec<Value> = (0..SIDES).map(|i| json!({"id": format!("k{}", i + 1), "type": "parallel", "a": i, "b": i + SIDES})).collect();
    constraints.push(json!({"id": format!("k{}", SIDES + 1), "type": "offset_distance", "output": outside(0), "reverse": true, "value": 1.0}));
    let sources: Vec<Value> = (0..SIDES).map(|i| json!([held(i), true])).collect();
    let outputs: Vec<String> = (0..SIDES).map(outside).collect();
    let design = json!({"format": "solidcraft/96", "name": "lines", "next_id": 4, "params": [], "units": "mm", "features": [
        {"id": 1, "name": "Cylinder1", "type": "cylinder", "axis": [sin, 0.0, cos], "base": [-50.0 * sin, 0.0, -50.0 * cos], "height": "100",
            "radius": "4", "operation": "new_body", "body_names": ["Rod"], "suppressed": false},
        {"id": 2, "name": "Sketch1", "type": "sketch", "plane": {"name": "XY", "type": "origin"}, "suppressed": false, "sketch": {
            "points": points, "curves": curves, "constraints": constraints, "counters": {"j": 1, "k": SIDES + 1, "l": 2 * SIDES, "p": 2 * SIDES},
            "links": [{"id": "j1", "kind": "intersect", "source": {"body": "Rod", "type": "body"}}],
            "offsets": [{"closed": true, "distance": -1.0, "sources": sources, "outputs": outputs}]}},
        {"id": 3, "name": "Extrude1", "type": "extrude", "sketch": 2, "profiles": {"type": "all"}, "operation": "new_body", "body_names": ["Plate"],
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "2"}, "suppressed": false},
    ]});
    let mut s = Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
    plate_is(&mut s, 2.0 * area, 1e-6, "as saved");
    let kept: Vec<String> = (0..SIDES).map(held).collect();
    assert!(kept.iter().all(|id| curve_ids(&s).contains(id)), "{:?}", curve_ids(&s));
    run(&mut s, "timeline.edit", json!({"feature": 3, "set": {"extent": {"distance": "3"}}}));
    plate_is(&mut s, 3.0 * area, 1e-6, "3 thick");
    if let Some(rod) = s.doc_mut().feature_mut(1)
        && let solidcraft_doc::FeatureKind::Cylinder { radius, .. } = &mut rod.kind
    {
        *radius = "6".into();
    }
    s.refresh();
    let sketch = s.model.result(2).and_then(|r| r.error.as_ref()).expect("the lines are no section of the wider rod").to_string();
    assert!(sketch.contains("vanished"), "{sketch}");
    assert!(!s.model.state().bodies.iter().any(|b| b.name == "Plate"), "no plate of the old size");
}
