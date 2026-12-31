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
/// Their order may change with the size: a section rebuilt for it goes after the sketch's own curves.
fn follows(fixture: &str, saved: f64, edit: Value, back: Value, edited: f64, tolerance: f64) {
    let sorted = |s: &Session| {
        let mut ids = curve_ids(s);
        ids.sort();
        ids
    };
    let mut s = opened(fixture);
    let ids = curve_ids(&s);
    plate_is(&mut s, saved, tolerance, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    plate_is(&mut s, saved, tolerance, "computed again");
    assert_eq!(curve_ids(&s), ids, "computed again");
    let ids = sorted(&s);

    let mut s = opened(fixture);
    run(&mut s, "timeline.edit", edit);
    plate_is(&mut s, edited, tolerance, "edited first");
    assert_eq!(sorted(&s), ids, "edited first");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved-again.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    plate_is(&mut s, edited, tolerance, "saved again");
    run(&mut s, "timeline.edit", back);
    plate_is(&mut s, saved, tolerance, "put back");
    assert_eq!(sorted(&s), ids, "put back");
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

/// A rod with 12 sides and round corners, swept round a bend by 0.52.0, and a disc of radius 30 and
/// thickness 2 round its section, which is the disc's hole. The corner arcs as 0.68.0 fitted them end
/// up to 0.0014 mm beside the sides, so 0.68.0 and 0.75.0 lost the hole and gave 1800π = 5654.867
/// (#42694). The section is the rod's outline, of area 1081.819234, which the fitted arcs meet within
/// 0.003. Its curves have the ids 0.75.0 gives them, as steps made there name them.
#[test]
fn a_hole_of_a_section_saved_by_0_52_0_stays() {
    const FIXTURE: &str = "section-rounded-sweep-0.52.0.sc";
    let disc = |height: f64| height * (900.0 * std::f64::consts::PI - 1_081.819_233_654);
    let is = |s: &mut Session, volume: f64, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let bodies = run(s, "inspect.measure", json!({}));
        let disc = bodies["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == "Disc").expect("the disc");
        let got = disc["volume_mm3"].as_f64().expect("a volume");
        assert!((got - volume).abs() < 6e-3, "{when}: {got}, not {volume}");
    };
    let mut s = opened(FIXTURE);
    run(&mut s, "timeline.compute_all", json!({}));
    is(&mut s, disc(2.0), "computed again");
    let mut now = curve_ids(&s);
    now.sort();
    let mut ids: Vec<String> = (2..=13).map(|i| format!("l{i}")).chain((13..=24).map(|i| format!("a{i}"))).chain(["c1".into()]).collect();
    ids.sort();
    assert_eq!(now, ids);

    let feature = |s: &Session, name: &str| s.doc.find_feature(name).expect(name).id;
    let (plane, plate) = (feature(&s, "P"), feature(&s, "Extrude1"));
    let mut s = opened(FIXTURE);
    run(&mut s, "timeline.edit", json!({"feature": plate, "set": {"extent": {"distance": "3"}}}));
    run(&mut s, "timeline.compute_all", json!({}));
    is(&mut s, disc(3.0), "edited first");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved-again.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    is(&mut s, disc(3.0), "saved again");
    // Cut in the middle of the same straight end, the old reading has two lines for each corner arc.
    // They meet, so the hole stays as 0.75.0 makes it, of area 1081.247.
    run(&mut s, "timeline.edit", json!({"feature": plane, "set": {"plane.t": "0.5"}}));
    is(&mut s, 3.0 * (900.0 * std::f64::consts::PI - 1_081.247), "plane moved");
    run(&mut s, "timeline.edit", json!({"feature": plane, "set": {"plane.t": "0.3"}}));
    is(&mut s, disc(3.0), "plane moved back");
}

/// A rod with 8 uneven sides, swept as the one above and cut at a slant by 0.52.0, in a circle of radius
/// 45. The rod's outline is 866.047574 in area and leans by the bend's angle, so its section is 1032.643.
/// The arcs' ends are up to 0.012 mm beside the sides. Joined, they are still arcs of a circle: the
/// sketch solves, so the circle takes a new radius, and the curves keep their ids after that is saved.
#[test]
fn a_slanting_section_saved_by_0_52_0_closes_and_solves() {
    let whole = |s: &mut Session, radius: f64, when: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{when}: {:?}", s.model.results);
        let bodies = run(s, "inspect.measure", json!({}));
        let disc = bodies["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == "Disc").expect("the disc");
        let (got, volume) = (disc["volume_mm3"].as_f64().expect("a volume"), 2.0 * std::f64::consts::PI * radius * radius);
        assert!((got - volume).abs() < 1e-2, "{when}: {got}, not {volume}");
        let sketch = run(s, "sketch.inspect", json!({"sketch": "S"}));
        let areas = sketch["profiles"].as_array().into_iter().flatten().filter_map(|p| p["area_mm2"].as_f64());
        let section = areas.fold(f64::INFINITY, f64::min);
        assert!((section - 1_032.643).abs() < 0.1, "{when}: {section} of {}", sketch["profiles"]);
    };
    let mut s = opened("section-rounded-sweep-slant-0.52.0.sc");
    run(&mut s, "timeline.compute_all", json!({}));
    whole(&mut s, 45.0, "computed again");
    let ids = curve_ids(&s);
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "radius", "value": "44"}));
    run(&mut s, "sketch.finish", json!({}));
    whole(&mut s, 44.0, "a new radius");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved-again.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    whole(&mut s, 44.0, "saved again");
    assert_eq!(curve_ids(&s), ids);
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
    let plate = |radius: f64, thickness: f64| {
        let (a, b) = (radius / 5f64.to_radians().det_cos(), radius);
        let steps = 4096;
        let turn = std::f64::consts::TAU / f64::from(steps);
        let length: f64 = (0..steps).map(|i| f64::from(i) * turn).map(|t| (a * t.det_sin()).det_hypot(b * t.det_cos())).sum::<f64>() * turn;
        let area = std::f64::consts::PI * a * b + length + std::f64::consts::PI;
        thickness * area
    };
    let height = |mm: &str| json!({"feature": 3, "set": {"extent": {"distance": mm}}});
    follows("section-splines-0.73.0.sc", plate(4.0, 2.0), height("3"), height("2"), plate(4.0, 3.0), 1e-4);
    follows("section-splines-0.73.0.sc", plate(4.0, 2.0), rod("5"), rod("4"), plate(5.0, 2.0), 0.2);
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
