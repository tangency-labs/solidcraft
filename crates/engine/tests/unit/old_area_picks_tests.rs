//! #19163: areas of a sketch picked by their number, in designs saved by older releases. Each
//! `equal-areas-<release>.sc` was saved by that release's command line, as steps only: every area of ten
//! sketches as its own body, named after where that release built it (`Rim 200 at 180.25 -80.11 size 52.65`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name)
}

/// Opens the design at `path`: the session, and the steps the reply says to check, in one message.
fn open(path: &std::path::Path) -> (Session, Vec<String>, Value) {
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(opened["errors"], 0, "{opened}");
    let said = opened["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let check: Vec<_> = said.filter_map(solidcraft_doc::old_profile_places::PicksToCheck::read).collect();
    assert!(check.len() <= 1 && check.iter().all(|c| c.more == 0), "{opened}");
    let check = check.iter().flat_map(|c| &c.steps).map(|step| (*step).to_owned()).collect();
    (s, check, opened)
}

/// The bodies that aren't where their names say, by the sketch they are of.
fn misplaced(s: &Session) -> Vec<String> {
    let mut wrong = Vec::new();
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 73);
    for b in &state.bodies {
        let (sketch, place) = b.name.split_once(" at ").unwrap();
        let numbers: Vec<f64> = place.split(' ').filter_map(|n| n.parse().ok()).collect();
        let [x, y, size] = numbers[..] else { panic!("{}", b.name) };
        let m = solidcraft_kernel::measure(&b.body).unwrap();
        let middle = (m.bbox.min + m.bbox.max) * 0.5;
        if (middle.x - x).abs() > 0.02 || (middle.y - y).abs() > 0.02 || (m.volume - size).abs() > 0.02 {
            wrong.push(sketch.to_owned());
        }
    }
    wrong
}

/// Every pick by number of a design, as its text has it.
fn numbers(design: &str) -> Vec<(u64, Value)> {
    let design: Value = serde_json::from_str(design).unwrap();
    let features = design["features"].as_array().unwrap();
    features.iter().filter(|f| f["profiles"]["type"] == "indices").map(|f| (f["id"].as_u64().unwrap(), f["profiles"]["indices"].clone())).collect()
}

fn saved_again(s: &Session) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("again.sc");
    std::fs::write(&path, s.doc.to_json_checked().unwrap()).unwrap();
    (dir, path)
}

/// The sketch each feature before `id` last made, by name.
fn sketch_of(s: &Session, id: u64) -> String {
    let mut sketches = s.doc.features.iter().filter(|f| f.id < id && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. }));
    sketches.next_back().unwrap().name.clone()
}

/// 0.62.0 numbered areas of one size in another order. On main before, 15 of the 73 areas of the design
/// 0.60.2 saved and 50 of the one 0.49.1 saved were built as another area, without a word. Where circles
/// cross, the order also hung on the system's sines and square roots: such a pick is said, right or not.
#[test]
fn an_area_picked_by_number_in_an_older_design_stays_that_area() {
    for release in ["0.49.1", "0.60.2", "0.76.0"] {
        let path = fixture(&format!("equal-areas-{release}.sc"));
        let (s, check, opened) = open(&path);
        let told = |s: &Session| -> Vec<String> { misplaced(s).into_iter().filter(|sketch| !sketch.starts_with("Rim ")).collect() };
        assert_eq!(told(&s), [""; 0], "{release}");
        let circles: BTreeSet<String> = check.iter().map(|step| sketch_of(&s, s.doc.features.iter().find(|f| f.name == *step).unwrap().id)).collect();
        if release == "0.49.1" {
            assert!(misplaced(&s).len() <= 2, "{:?}", misplaced(&s));
            assert_eq!(circles.iter().collect::<Vec<_>>(), ["Notch", "Rim 182", "Rim 200", "Two circles"], "{opened}");
            // Every piece of those but the lens of the two circles, which has no twin: 16 + 12 + 4 + 2.
            assert_eq!(check.len(), 34);
        } else {
            assert_eq!((misplaced(&s).len(), check.len()), (0, 0), "{release}: {opened}");
        }
        let (before, after) = (numbers(&std::fs::read_to_string(&path).unwrap()), numbers(&s.doc.to_json_checked().unwrap()));
        assert_eq!(before == after, release == "0.76.0", "{release}: only the picks of designs from before 0.62.0 change");
        // Once: the design saved again is one of today's.
        let (_dir, again) = saved_again(&s);
        let first = misplaced(&s);
        let (s, check, _) = open(&again);
        assert_eq!(numbers(&s.doc.to_json_checked().unwrap()), after, "{release}");
        assert_eq!((misplaced(&s), check), (first, Vec::new()), "{release}");
    }
}

/// The bodies of `hairline-area-<release>.sc` that aren't where their names say. That release's command line
/// saved it, as steps only: each area but the hairline as its own body 2 mm high, named after where that
/// release built it (`At 7.00 2.06 size 61.582`). The sketch has a circle of r 7 that rises 5e-7 mm over a
/// line, then a line and a spline that weaves over it six times. All six pieces there have the same two
/// curves, so they are picked by number.
fn off_their_places(s: &Session) -> Vec<String> {
    let state = s.model.state();
    let off = |b: &&solidcraft_doc::ModelBody| {
        let (x, rest) = b.name.strip_prefix("At ").unwrap().split_once(' ').unwrap();
        let (y, size) = rest.split_once(" size ").unwrap();
        let [x, y, size] = [x, y, size].map(|n| n.parse::<f64>().unwrap());
        let m = solidcraft_kernel::measure(&b.body).unwrap();
        (m.centroid.x - x).abs() > 0.01 || (m.centroid.y - y).abs() > 0.01 || (m.volume - size).abs() > 0.01
    };
    state.bodies.iter().filter(off).map(|b| b.name.clone()).collect()
}

/// #46902: 0.80.0 took the cap where a circle rises a hair over a line out of the list of areas, and each
/// area after it got a number one lower. A design 0.79.0 saved then built five of its six areas picked by
/// number as another one, and the last not at all. Now each is the area it was, also saved again, and so is
/// one picked by its curves. What 0.80.0 saved has today's numbers and keeps them.
#[test]
fn an_area_picked_by_number_after_a_hairline_cap_stays_that_area() {
    for (release, before, after) in [("0.79.0", 2..8, 1..7), ("0.80.0", 1..7, 1..7)] {
        let path = fixture(&format!("hairline-area-{release}.sc"));
        let picked = |design: &str| numbers(design).into_iter().map(|(_, n)| n).collect::<Vec<_>>();
        let each = |places: std::ops::Range<usize>| places.map(|n| json!([n])).collect::<Vec<_>>();
        assert_eq!(picked(&std::fs::read_to_string(&path).unwrap()), each(before), "{release}: as saved");
        let (s, check, opened) = open(&path);
        assert_eq!((s.model.state().bodies.len(), off_their_places(&s)), (7, Vec::new()), "{release}: {opened}");
        assert_eq!(check, [""; 0], "{release}: nothing to check");
        assert_eq!(picked(&s.doc.to_json_checked().unwrap()), each(after.clone()), "{release}");
        // Once: saved again, it is one of today's.
        let (_dir, again) = saved_again(&s);
        let (s, _, opened) = open(&again);
        assert_eq!((s.model.state().bodies.len(), off_their_places(&s)), (7, Vec::new()), "{release}, saved again: {opened}");
        assert_eq!(picked(&s.doc.to_json_checked().unwrap()), each(after), "{release}, saved again");
    }
}

/// The cap itself is no area now: picked with others it is left out, and alone its step fails (up to
/// 0.79.0 it made a body of next to no thickness) and does not take the area that has its number now.
#[test]
fn a_hairline_cap_picked_by_number_takes_no_other_area() {
    let saved = std::fs::read_to_string(fixture("hairline-area-0.79.0.sc")).unwrap();
    let pick = r#""indices":[7]"#;
    assert_eq!(saved.matches(pick).count(), 1);
    let now = |indices: &str| {
        let d = solidcraft_doc::Document::from_json(&saved.replace(pick, &format!(r#""indices":{indices}"#))).unwrap();
        numbers(&d.to_json_checked().unwrap()).pop().unwrap().1
    };
    assert_eq!(now("[1,7]"), json!([6]));
    assert_eq!(now("[2,1,0]"), json!([1, 0]));
    let alone = now("[1]");
    assert!(alone[0].as_u64().unwrap() >= 7, "no area has the number {alone}");
}

/// A slab saved by 0.48.1 whose notch, picked by a point at (28, 0), has a twin at (-28, 0), and one lobe of
/// three circles in a row, picked at (4, 0). Both were on the other side (the notch cut nothing).
#[test]
fn one_area_picked_by_a_point_in_0_48_1_stays_on_its_side() {
    // The 40 x 20 x 4 mm slab less the part of the r 5 disc round (25, 0) outside the r 25 circle: 40.938 mm².
    let (s, check, _) = open(&fixture("notched-plate-0.48.1.sc"));
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
    assert!((volume(&s) - 3036.247).abs() < 1e-3, "{}", volume(&s));
    assert_eq!(check, ["Notch"]);
    let (s, check, _) = open(&fixture("three-circles-0.48.1.sc"));
    assert!((lobe_x(&s, 0) - 3.717).abs() < 1e-3);
    assert_eq!(check, ["P"]);
}

/// How far along x the middle of the material of body `at` is.
fn lobe_x(s: &Session, at: usize) -> f64 {
    solidcraft_kernel::measure(&s.model.state().bodies[at].body).unwrap().centroid.x
}

/// Every way into a design brings such a pick up to date, and only once: a design placed in another one, that
/// part read again from its file, and its component copied into a third.
#[test]
fn an_area_of_an_older_design_keeps_its_side_where_it_is_placed_and_pasted() {
    let path = fixture("three-circles-0.48.1.sc");
    let run = |s: &mut Session, command: &str, params: Value| s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));

    let mut host = crate::session();
    // Said at each read of the file: the part's own number is as its old release saved it.
    let told = |said: Value| {
        let named = |w: &str| w.contains("three-circles") && w.contains("`P`: check which area it uses");
        assert_eq!(said["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| named(w)).count(), 1, "{said}");
    };
    told(run(&mut host, "component.insert_design", json!({"path": path.to_string_lossy()})));
    assert_eq!(host.model.state().bodies.len(), 1);
    assert!((lobe_x(&host, 0) - 3.717).abs() < 1e-3, "placed");
    told(run(&mut host, "component.update_links", json!({"force": true})));
    assert!((lobe_x(&host, 0) - 3.717).abs() < 1e-3, "placed, read again");

    // Opened itself, the lobe made in a component of its own, and that copied with its history.
    let (mut s, _, _) = open(&path);
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Body1"], "component": "Part"}));
    let part = s.doc.components.iter().find(|c| c.name == "Part").unwrap().id;
    let occurrence = s.doc.occurrence_of(part).unwrap().id;
    let mut target = crate::session();
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    assert_eq!(target.model.state().bodies.len(), 1);
    assert!((lobe_x(&target, 0) - 3.717).abs() < 1e-3, "pasted");
    let (_dir, again) = saved_again(&target);
    assert!((lobe_x(&open(&again).0, 0) - 3.717).abs() < 1e-3, "pasted, saved and opened");
}

/// Up to 0.44 an ellipse another one cuts ended in a straight chord, and up to 0.41 two arcs met where
/// their circles cross: the areas of such pieces differed a little from today's, and with them the order
/// of those of one size. Every step whose area came out as another one is among those the open names.
#[test]
fn an_area_whose_old_number_cannot_be_told_is_said() {
    let (s, check, _) = open(&fixture("equal-areas-0.40.0.sc"));
    let unsure: BTreeSet<&str> = check.iter().map(String::as_str).collect();
    assert_eq!(unsure.len(), check.len(), "each once");
    for (id, was) in numbers(&std::fs::read_to_string(fixture("equal-areas-0.40.0.sc")).unwrap()) {
        let sketch = sketch_of(&s, id);
        let told = unsure.contains(s.doc.feature(id).unwrap().name.as_str());
        // The lens between the two circles has no twin.
        let alone = sketch == "Two circles" && was == json!([2]);
        assert_eq!(told, sketch != "Sectors" && !alone, "{sketch}: {was}");
    }
    assert!(!misplaced(&s).iter().any(|sketch| sketch == "Sectors"));
    // Saved again, it says so no more.
    let (_dir, again) = saved_again(&s);
    assert_eq!(open(&again).1, [""; 0]);
}

/// The outline wall of one lobe of three circles in a row, picked by its number in 0.60.2: r 2 round (3, 0)
/// less r 3 round (0, 0). A thin extrude's pick is brought up to date and said as any other; on main before,
/// the wall was round the lobe on the other side, at x = -3.6, without a word.
#[test]
fn a_thin_extrude_of_an_area_picked_by_number_stays_on_its_side() {
    let (s, check, _) = open(&fixture("thin-lobe-0.60.2.sc"));
    assert!((lobe_x(&s, 0) - 3.6).abs() < 0.01, "{}", lobe_x(&s, 0));
    assert_eq!(check, ["Wall"]);
}

/// With the model the old release saved, the design is compared with it as any other: the pick 0.60.2 saved
/// builds the same lobe again, so nothing is said. The model 0.40.0 saved is too old to be read, so there is
/// nothing to compare with: the open says to check the pick, which is another lobe now.
#[test]
fn an_older_design_with_its_model_is_judged_by_that() {
    let (s, check, opened) = open(&fixture("equal-lobe-with-model-0.60.2.sc"));
    assert_eq!(check, [""; 0], "{opened}");
    assert!(!opened.to_string().contains("differently"), "{opened}");
    let state = s.model.state();
    let [body] = state.bodies.as_slice() else { panic!("one lobe") };
    let bounds = solidcraft_kernel::measure(&body.body).unwrap().bbox;
    assert!(bounds.min.x > 100.0, "the lobe on the right of the middle at x = 100: {bounds:?}");
    assert_eq!(open(&fixture("equal-lobe-with-model-0.40.0.sc")).1, ["Lobe"]);
}

/// A suppressed step and one after the timeline marker have no body to compare, and the design saved again
/// says nothing more: the open names them, also where the model 0.60.2 saved is compared with the rebuild,
/// at once or, in a window, beside it, or was at an earlier open. Without that model it names the built one
/// too. Each wall is [`a_thin_extrude_of_an_area_picked_by_number_stays_on_its_side`]'s, or the one across.
#[test]
fn a_step_that_is_not_built_is_named_whatever_model_the_design_has() {
    let path = fixture("walls-not-built-with-model-0.60.2.sc");
    let (s, check, opened) = open(&path);
    assert_eq!((s.model.state().bodies.len(), s.doc.marker), (1, Some(3)));
    assert!((lobe_x(&s, 0) - 3.6).abs() < 0.01, "{}", lobe_x(&s, 0));
    assert_eq!(check, ["Wall not built", "Wall after the marker"], "{opened}");

    // Again with the model this build kept at that open, and in a window: with 0.60.2's model taken
    // (`reuse_import` false: not the one kept here), with the one kept here, and in steps.
    assert_eq!(open(&path).1, check, "opened again");
    for (reuse, stepped) in [(false, false), (true, false), (true, true)] {
        let mut window = crate::session();
        window.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        let params = json!({"path": path.to_string_lossy(), "reuse_import": reuse});
        let opened = if stepped {
            let mut steps = crate::OpenSteps::start(&params, window.validation()).unwrap().unwrap();
            while steps.step() {}
            steps.finish(&mut window).unwrap()
        } else {
            window.execute("doc.open", &params).unwrap()
        };
        assert!(reuse || window.rechecking(), "0.60.2's model is taken, and the design rebuilt beside the window");
        let said: Vec<_> = opened["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("check which")).collect();
        assert!(matches!(said[..], [one] if one.starts_with("`Wall not built`, `Wall after the marker`: ")), "{reuse} {stepped}: {opened}");
    }

    // Its steps alone, as 0.60.2 has them.
    let dir = tempfile::tempdir().unwrap();
    let steps = dir.path().join("walls.sc");
    let mut container = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let text = std::io::read_to_string(container.by_name("document.json").unwrap()).unwrap();
    std::fs::write(&steps, text).unwrap();
    assert_eq!(open(&steps).1, ["Wall", "Wall not built", "Wall after the marker"]);
    let (_dir, again) = saved_again(&s);
    assert_eq!(open(&again).1, [""; 0]);
}

/// Such a design says nothing when the picked area has no other of its size to be taken for: here the lens of
/// two circles, r 10 round (0, 0) and r 8 round (12, 0), saved by 0.40.0 with its model.
#[test]
fn an_area_with_no_other_of_its_size_opens_quietly_from_an_old_design() {
    let (s, check, opened) = open(&fixture("lens-with-model-0.40.0.sc"));
    assert_eq!(check, [""; 0], "{opened}");
    assert!(matches!(&s.doc.features.last().unwrap().kind, solidcraft_doc::FeatureKind::Extrude { .. }));
    // The circles cross at x = (10² - 8² + 12²) / 24 = 7.5; the lens reaches from 12 - 8 to 10.
    let bounds = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().bbox;
    assert!((bounds.min.x - 4.0).abs() < 1e-6 && (bounds.max.x - 10.0).abs() < 1e-6, "{bounds:?}");
}

/// 0.81.0 and before missed an area beside another where a side of it is drawn twice, here a plate's rounded
/// corner (#44824). Since it is found (#44941), each area after it has a number one higher. A design saved
/// then, by either release, still builds each area it picks by number, also saved again. The steps are
/// named as in [`off_their_places`]. The plate's right part is picked by its curves, and the six pieces
/// of a spline that weaves over a line by their numbers.
#[test]
fn an_area_picked_by_number_after_one_beside_a_doubled_arc_stays_that_area() {
    for release in ["0.79.0", "0.80.0"] {
        let path = fixture(&format!("doubled-arc-{release}.sc"));
        let picked = |design: &str| numbers(design).into_iter().map(|(_, n)| n).collect::<Vec<_>>();
        let each = |places: std::ops::Range<usize>| places.map(|n| json!([n])).collect::<Vec<_>>();
        assert_eq!(picked(&std::fs::read_to_string(&path).unwrap()), each(1..7), "{release}: as saved");
        let (s, check, opened) = open(&path);
        assert_eq!((s.model.state().bodies.len(), off_their_places(&s)), (7, Vec::new()), "{release}: {opened}");
        assert_eq!(check, [""; 0], "{release}: nothing to check");
        assert_eq!(picked(&s.doc.to_json_checked().unwrap()), each(2..8), "{release}");
        // Once: saved again, it is one of today's.
        let (_dir, again) = saved_again(&s);
        let (s, _, opened) = open(&again);
        assert_eq!((s.model.state().bodies.len(), off_their_places(&s)), (7, Vec::new()), "{release}, saved again: {opened}");
        assert_eq!(picked(&s.doc.to_json_checked().unwrap()), each(2..8), "{release}, saved again");
    }
}

/// Of several areas that one step picks, none is lost where today's list is longer than the one they were
/// picked from: its last area has the number that the older list had no area for. A number the older list
/// did not have goes on picking nothing.
#[test]
fn the_last_area_of_several_picked_by_number_stays_picked_where_more_are_found() {
    let mut design: Value = serde_json::from_str(&std::fs::read_to_string(fixture("doubled-arc-0.80.0.sc")).unwrap()).unwrap();
    let steps = [("Pick 6", json!([5, 6])), ("Pick 5", json!([7])), ("Pick 4", json!([8, 4]))].map(|(step, picks)| {
        let f = design["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == step).unwrap();
        f["profiles"]["indices"] = picks;
        f["id"].as_u64().unwrap()
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("several.sc");
    std::fs::write(&path, design.to_string()).unwrap();
    // Not by `open`: two of the steps pick an area that is none.
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let now: std::collections::BTreeMap<_, _> = numbers(&s.doc.to_json_checked().unwrap()).into_iter().collect();
    let [several, none, one_of_two] = steps.map(|id| now[&id].clone());
    assert_eq!(several, json!([6, 7]), "{opened}");
    assert_eq!(none, json!([9]), "no area, as 0.80.0 had none for it: {opened}");
    assert_eq!(one_of_two, json!([9, 5]), "the same beside another: {opened}");
}

/// 0.81.0 went out without #44941 and saves the older numbers in the next format, which lists no changes:
/// its areas stay too. The sketch and steps are 0.80.0's, which 0.81.0 numbers alike.
#[test]
fn an_area_picked_by_number_in_0_81_0_beside_a_doubled_arc_stays_that_area() {
    let mut design: Value = serde_json::from_str(&std::fs::read_to_string(fixture("doubled-arc-0.80.0.sc")).unwrap()).unwrap();
    design["format"] = json!("solidcraft/111");
    assert!(design.get("format_pending").is_none());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("0.81.0.sc");
    std::fs::write(&path, design.to_string()).unwrap();
    let (s, _, opened) = open(&path);
    assert_eq!((s.model.state().bodies.len(), off_their_places(&s)), (7, Vec::new()), "{opened}");
    // Once: saved again, it is one of today's.
    let (_dir, again) = saved_again(&s);
    let (s, _, opened) = open(&again);
    assert_eq!((s.model.state().bodies.len(), off_their_places(&s)), (7, Vec::new()), "saved again: {opened}");
}

/// A build of main that saved 0.81.0's format while it was pending, or the one after it, finds the area
/// already and lists the changes it knew: today's numbers, which stay.
#[test]
fn numbers_saved_since_the_area_is_found_stay_without_the_change_that_moves_older_ones() {
    for (format, changes) in [("solidcraft/111", json!(["weld-symbol-groove-depth"])), ("solidcraft/112", json!([]))] {
        let mut design: Value = serde_json::from_str(&std::fs::read_to_string(fixture("doubled-arc-0.80.0.sc")).unwrap()).unwrap();
        assert_eq!(design["format"], "solidcraft/110");
        design["format"] = json!(format);
        design["format_pending"] = changes;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("between.sc");
        std::fs::write(&path, design.to_string()).unwrap();
        let (s, _, opened) = open(&path);
        assert_eq!(numbers(&s.doc.to_json_checked().unwrap()), numbers(&design.to_string()), "{format}: {opened}");
    }
}

/// Where the list is the same as ever no number changes, not even one past the areas of the sketch as it is
/// stored: solved again it can have more. Here the plate's corner arc is drawn once.
#[test]
fn a_number_past_the_stored_areas_stays_where_the_list_is_the_same() {
    let mut design: Value = serde_json::from_str(&std::fs::read_to_string(fixture("doubled-arc-0.80.0.sc")).unwrap()).unwrap();
    let features = design["features"].as_array_mut().unwrap();
    // Without its second drawing, the last of the two arcs.
    let curves = features[0]["sketch"]["curves"].as_array_mut().unwrap();
    let second = curves.iter().rposition(|c| c["type"] == "arc").unwrap();
    curves.remove(second);
    for (step, picks) in [("Pick 5", json!([8])), ("Pick 6", json!([1, 8]))] {
        features.iter_mut().find(|f| f["name"] == step).unwrap()["profiles"]["indices"] = picks;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("once.sc");
    std::fs::write(&path, design.to_string()).unwrap();
    let was = numbers(&design.to_string());
    let mut s = crate::session();
    let opened = s.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(numbers(&s.doc.to_json_checked().unwrap()), was, "{opened}");
}

/// The areas of a few sketches, in the order they are listed: size and centre of each. A design can pick an
/// area by its place in this list, so a change that lists them otherwise takes other areas in every design
/// saved before (#16276, #46902, #44941). The table is what 0.80.0 listed, and the plate's left part, which
/// it did not find.
#[test]
#[allow(clippy::approx_constant)] // the size of half a circle of radius 2, as it is listed
fn areas_are_listed_in_the_order_saved_designs_count_them() {
    type Listed = (&'static str, Vec<(&'static str, Value)>, &'static [[f64; 3]]);
    let sketches: [Listed; 6] = [
        (
            "a corner arc drawn twice, and a wave",
            vec![
                ("sketch.arc.center_point", json!({"center": [7, 27], "start": [7, 34], "end": [0, 27], "clockwise": false})),
                (
                    "sketch.arc.center_point",
                    json!({"center": [6.99858589606213, 27.01006187234354], "start": [7, 34], "end": [5.070538509281007, 33.72883187156823], "clockwise": false}),
                ),
                ("sketch.line", json!({"points": [[72, 34], [7, 34]]})),
                ("sketch.line", json!({"points": [[5.2, 36], [5.2, 0]]})),
                ("sketch.line", json!({"points": [[5.2, 0], [72, 0]]})),
                ("sketch.line", json!({"points": [[72, 0], [72, 34]]})),
                ("sketch.line", json!({"points": [[27, 36], [27, -2]]})),
                ("sketch.line", json!({"points": [[-4, -40], [64, -40]]})),
                (
                    "sketch.spline.fit_point",
                    json!({"points": [[0, -45], [8, -35], [16, -45], [24, -35], [32, -45], [40, -35], [48, -45], [56, -35]]}),
                ),
            ],
            &[
                [741.06, 16.1, 17.0],
                [1530.0, 49.5, 17.0],
                [30.79, 7.0, -37.94],
                [30.79, 49.0, -42.06],
                [26.07, 40.23, -38.05],
                [26.07, 15.77, -41.95],
                [25.31, 32.05, -41.94],
                [25.31, 23.95, -38.06],
            ],
        ),
        (
            "circles on a line",
            vec![
                ("sketch.line", json!({"points": [[-10, 0], [70, 0]]})),
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 4})),
                ("sketch.circle.center", json!({"center": [15, 0], "radius": 4})),
                ("sketch.circle.center", json!({"center": [30, 0], "radius": 4})),
                ("sketch.circle.center", json!({"center": [45, 0], "radius": 4})),
                ("sketch.circle.center", json!({"center": [60, 0], "radius": 4})),
            ],
            &[
                [25.13, 0.0, 1.7],
                [25.13, 0.0, -1.7],
                [25.13, 15.0, 1.7],
                [25.13, 15.0, -1.7],
                [25.13, 30.0, 1.7],
                [25.13, 30.0, -1.7],
                [25.13, 45.0, 1.7],
                [25.13, 45.0, -1.7],
                [25.13, 60.0, 1.7],
                [25.13, 60.0, -1.7],
            ],
        ),
        (
            "a grid",
            vec![
                ("sketch.line", json!({"points": [[0, -2], [0, 32]]})),
                ("sketch.line", json!({"points": [[10, -2], [10, 32]]})),
                ("sketch.line", json!({"points": [[20, -2], [20, 32]]})),
                ("sketch.line", json!({"points": [[30, -2], [30, 32]]})),
                ("sketch.line", json!({"points": [[-2, 0], [32, 0]]})),
                ("sketch.line", json!({"points": [[-2, 10], [32, 10]]})),
                ("sketch.line", json!({"points": [[-2, 20], [32, 20]]})),
                ("sketch.line", json!({"points": [[-2, 30], [32, 30]]})),
            ],
            &[
                [100.0, 5.0, 5.0],
                [100.0, 5.0, 15.0],
                [100.0, 5.0, 25.0],
                [100.0, 15.0, 5.0],
                [100.0, 15.0, 15.0],
                [100.0, 15.0, 25.0],
                [100.0, 25.0, 5.0],
                [100.0, 25.0, 15.0],
                [100.0, 25.0, 25.0],
            ],
        ),
        (
            "a hairline cap, and a wave",
            vec![
                ("sketch.circle.center", json!({"center": [90, 30], "radius": 7})),
                ("sketch.line", json!({"points": [[75, 36.9999995], [105, 36.9999995]]})),
                ("sketch.line", json!({"points": [[-4, -40], [64, -40]]})),
                (
                    "sketch.spline.fit_point",
                    json!({"points": [[0, -45], [8, -35], [16, -45], [24, -35], [32, -45], [40, -35], [48, -45], [56, -35]]}),
                ),
            ],
            &[
                [153.94, 90.0, 30.0],
                [30.79, 7.0, -37.94],
                [30.79, 49.0, -42.06],
                [26.07, 40.23, -38.05],
                [26.07, 15.77, -41.95],
                [25.31, 32.05, -41.94],
                [25.31, 23.95, -38.06],
            ],
        ),
        (
            "circles in a circle",
            vec![
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
                ("sketch.circle.center", json!({"center": [-8, 0], "radius": 5})),
                ("sketch.circle.center", json!({"center": [8, 0], "radius": 5})),
                ("sketch.circle.center", json!({"center": [8, 0], "radius": 2})),
                ("sketch.line", json!({"points": [[-25, 0], [25, 0]]})),
            ],
            &[
                [549.78, 0.0, 9.4],
                [549.78, 0.0, -9.4],
                [39.27, -8.0, 2.12],
                [39.27, -8.0, -2.12],
                [32.99, 8.0, 2.36],
                [32.99, 8.0, -2.36],
                [6.28, 8.0, 0.85],
                [6.28, 8.0, -0.85],
            ],
        ),
        (
            "circles that cross",
            vec![
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 10})),
                ("sketch.circle.center", json!({"center": [12, 0], "radius": 10})),
                ("sketch.circle.center", json!({"center": [6, 10], "radius": 10})),
            ],
            &[
                [172.35, -3.28, -1.95],
                [172.35, 15.28, -1.95],
                [166.9, 6.0, 13.96],
                [52.35, 11.44, 6.43],
                [52.35, 0.56, 6.43],
                [46.9, 6.0, -2.94],
                [42.56, 6.0, 3.25],
            ],
        ),
    ];
    for (name, draw, want) in sketches {
        let mut s = crate::session();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "S", "project_edges": false})).unwrap();
        for (command, params) in &draw {
            s.execute(command, params).unwrap();
        }
        s.execute("sketch.finish", &json!({})).unwrap();
        let listed = s.execute("sketch.inspect", &json!({"sketch": "S"})).unwrap();
        let areas: Vec<[f64; 3]> = listed["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| [&p["area_mm2"], &p["centroid_sketch"][0], &p["centroid_sketch"][1]].map(|n| n.as_f64().unwrap()))
            .collect();
        let same = areas.len() == want.len() && areas.iter().zip(want).all(|(a, w)| a.iter().zip(w).all(|(a, w)| (a - w).abs() < 0.02));
        assert!(
            same,
            "{name}: the areas are listed as {areas:?}, not {want:?}. Saved designs pick areas by these places: \
             have `renumber_profiles` in crates/doc/src/format.rs put the older numbers right, then bring this table up to date"
        );
    }
}
