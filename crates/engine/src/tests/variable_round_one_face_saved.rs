//! Designs with a variable round on a cylinder's closed top rim, 1.405 at its start and 1.605 half
//! way round, that 0.70.0 and 0.73.0 made as one face. Split in two at its peak the face a later
//! step was picked on is gone, so a round that builds as one face stays one.

use super::*;

/// The rim's radius, and how much higher the designs are made than they were saved. The round only
/// moves up, so what that adds is the straight walls' section times this.
const RADIUS: f64 = 36.15;
const HIGHER: f64 = 16.0 - 15.37;
/// The measured volumes of the part at the two heights differ from that by 0.00095 mm3, 1.5e-8 of
/// the part's 63,000: twice that is allowed.
const MEASURED: f64 = 0.002;

fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{file}: rebuilt as it was saved, so nothing is said: {said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    s
}

/// The volume of `body` with its number of faces.
fn part(s: &mut Session, body: &str) -> (f64, usize) {
    let state = s.world_state().unwrap();
    let body = &state.body(body).unwrap().body;
    (solidcraft_kernel::measure_mass(body).unwrap().volume, body.face_count())
}

/// The area of the face of Part with this name.
fn face_area(s: &mut Session, name: &str) -> f64 {
    let reply = run(s, "model.faces", json!({"body": "Part"}));
    let faces = reply["faces"].as_array().unwrap();
    faces.iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("{name}: {reply}"))["area"].as_f64().unwrap()
}

/// `test` as tests run, always certified, and as the app runs it: with the design's own "Certify
/// geometry", off unless it is switched on.
fn both_ways(test: impl Fn()) {
    test();
    solidcraft_kernel::rigor::following_designs(test);
}

/// An Offset copy at distance 0 picked on the round, a quarter of the way round. It was lost, with
/// a message to pick the face again, and the part no longer followed its height.
#[test]
fn a_copy_of_a_variable_round_saved_by_0_70_0_and_0_73_0_is_still_there_and_follows_the_height() {
    both_ways(copies_follow_the_height);
}

fn copies_follow_the_height() {
    for file in ["variable-round-copied-0.70.0.sc", "variable-round-copied-0.73.0.sc"] {
        let mut s = opened(file);
        let (saved, faces) = part(&mut s, "Part");
        assert!((saved - 62992.081923).abs() < 1e-5, "{file}: as saved, {saved}");
        assert_eq!(faces, 4, "{file}");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "16"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
        let (higher, faces) = part(&mut s, "Part");
        let added = PI * RADIUS * RADIUS * HIGHER;
        assert!((higher - saved - added).abs() < MEASURED, "{file}: {higher} from {saved}, {added} more");
        assert_eq!(faces, 4, "{file}");
        // the copy is the whole round: its area is the face's
        let copy = s.world_state().unwrap().body("Copy").unwrap().body.clone();
        assert_eq!(copy.face_count(), 1, "{file}");
        let copied = copy.face_area(0).unwrap().unwrap();
        let round = face_area(&mut s, "F2:blend(F1:side|F1:top)");
        assert!((copied - round).abs() < 1e-5 * round, "{file}: {copied} of {round}");
    }
}

/// The same steps as a release saved them, when the round was one face: the copy's pick lies a quarter
/// of the way round, under the round's own name. However many faces the round has here, the copy is
/// all of it, never the one face that kept the name (scx starts this rim with a piece of a ball of
/// 0.0031 mm2), and it follows the height. A quarter round of radius r at a rim of radius R has the
/// area 2 pi r (pi / 2 (R - r) + r), which grows with r: this one's lies between that of its least
/// radius and that of its largest.
#[test]
fn a_pick_saved_on_a_round_of_one_face_is_the_whole_round_however_many_faces_it_has() {
    let area = |r: f64| 2.0 * PI * r * (PI / 2.0 * (RADIUS - r) + r);
    for height in [15.37, 16.0] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": RADIUS, "height": height, "base": [0, 0, 0], "body_name": "Part"}));
        let law = json!({"edges": [[0, RADIUS, height]], "radius": 1.405, "type": "variable", "radius2": 1.405, "start": [RADIUS, 0, height], "mid": [[0.5, 1.605]]});
        run(&mut s, "solid.fillet", law);
        run(
            &mut s,
            "surface.offset",
            json!({"body": "Part", "faces": [[0, 35.709196, height - 15.37 + 14.929196]], "distance": 0, "body_name": "Copy"}),
        );
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let copy = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["type"] == "surface_offset").unwrap();
        copy["face_names"] = json!(["F2:blend(F1:side|F1:top)"]);
        copy["faces"] = json!([[0.0, 35.709196, 14.929196]]);
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let reply = run(&mut s, "model.faces", json!({"body": "Part"}));
        let of_round = |f: &&Value| f["name"].as_str().is_some_and(|n| n.starts_with("F2:blend("));
        let round: f64 = reply["faces"].as_array().unwrap().iter().filter(of_round).map(|f| f["area"].as_f64().unwrap()).sum();
        let copy = s.world_state().unwrap().body("Copy").unwrap().body.clone();
        let copied: f64 = (0..copy.face_count()).map(|f| copy.face_area(f).unwrap().unwrap()).sum();
        assert!((copied - round).abs() < 1e-5 * round, "{height}: {copied} of {round}");
        assert!(copied > area(1.405) && copied < area(1.605), "{height}: {copied}, not from {} to {}", area(1.405), area(1.605));
    }
}

/// A notch cut through the round, with a chamfer on its edge that also takes a corner off the
/// round. The part was kept as saved and no longer followed its height.
#[test]
fn a_notch_through_a_variable_round_saved_by_0_73_0_follows_the_height() {
    both_ways(notch_follows_the_height);
}

fn notch_follows_the_height() {
    let mut s = opened("variable-round-notched-0.73.0.sc");
    let (saved, faces) = part(&mut s, "Part");
    // the walls stand on the bottom less the notch's floor, the chamfer taken off both
    let section = face_area(&mut s, "F1:bottom") - face_area(&mut s, "F3:-z");
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "16"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (higher, faces_higher) = part(&mut s, "Part");
    assert!((higher - saved - section * HIGHER).abs() < MEASURED, "{higher} from {saved}, {} more", section * HIGHER);
    assert_eq!(faces, faces_higher);
}

/// Three rims refused before #36858: its wider search for where the round's two halves cross still
/// builds them, now after the way before has refused. The volumes are the exact ones: at each angle
/// the section loses the piece between the corner and the ball's arc, turned about the axis, summed
/// over the angle. The cylinders are within 0.0001 mm3 of theirs and the cone within 0.003.
/// Built as the app does: certified, the way before still makes the cylinders' rounds as one face.
#[test]
fn rims_only_the_wider_crossing_search_builds_are_rounded() {
    solidcraft_kernel::rigor::following_designs(|| {
        for (bottom, top, height, ends, middle, exact, within) in [
            (18.32, 18.32, 30.77, 3.178, 3.197765, 32202.262007, 1e-4),
            (28.62, 28.62, 37.89, 2.524, 2.553727, 97258.224825, 1e-4),
            (33.98, 31.66, 21.59, 1.067, 1.346961, 73042.306445, 3e-3),
        ] {
            let mut s = Session::default();
            if bottom == top {
                run(&mut s, "solid.cylinder", json!({"radius": top, "height": height, "base": [0, 0, 0], "operation": "new", "body_name": "Part"}));
            } else {
                run(&mut s, "solid.cone", json!({"radius": bottom, "top_radius": top, "height": height, "base": [0, 0, 0], "body_name": "Part"}));
            }
            run(
                &mut s,
                "solid.fillet",
                json!({"edges": [[0, top, height]], "radius": ends, "type": "variable", "radius2": ends, "start": [top, 0, height], "mid": [[0.5, middle]]}),
            );
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{top}: {:?}", s.model.results);
            let (volume, faces) = part(&mut s, "Part");
            assert!((volume - exact).abs() < within, "{top}: {volume}");
            assert_eq!(faces, 5, "{top}: split at the peak");
        }
    });
}
