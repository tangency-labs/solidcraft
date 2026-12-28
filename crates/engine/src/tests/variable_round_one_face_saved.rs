//! Designs with a variable round on a cylinder's closed top rim, 1.405 at the rim's one vertex and
//! 1.605 half way round, that 0.70.0 and 0.73.0 made as one face. They open as they were saved, and
//! rebuilt they are the shape their inputs give.

use super::*;

/// The rim's radius.
const RADIUS: f64 = 36.15;
/// How far a rebuilt volume may lie from the exact one: 3e-8 of the part's 63,000.
const MEASURED: f64 = 0.002;

/// `file` opened: Part is kept as it was saved, and the notice says so. Which of its two reasons the notice
/// gives, that the rebuild differs or that it could not be verified, is as the comparison ends.
fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = part_volume(&mut s);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently") || said.contains("Kept Part Saved Model"), "{file}: {said}");
    assert!(s.doc.find_feature("Part Saved Model").is_some(), "{file}: {said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    let kept = part_volume(&mut s);
    assert!((kept - shown).abs() < 1e-6, "{file}: kept as saved, {kept} for {shown}");
    s
}

/// The rebuilt bodies of `s` in place of the saved ones, and then its height changed to 16: Part has the
/// `exact` volumes at the two heights.
fn rebuilt_at_both_heights(s: &mut Session, exact: [f64; 2], file: &str, each: impl Fn(&mut Session, &str)) {
    run(s, "timeline.use_rebuilt", json!({}));
    for (height, exact) in ["15.37", "16"].into_iter().zip(exact) {
        run(s, "parameters.change", json!({"name": "H", "expression": height}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}, {height} high: {:?}", s.model.results);
        let volume = part_volume(s);
        assert!((volume - exact).abs() < MEASURED, "{file}, {height} high: {volume} for {exact}");
        each(s, height);
    }
}

fn part_volume(s: &mut Session) -> f64 {
    part(s, "Part").0
}

/// The volume of `body` with its number of faces.
fn part(s: &mut Session, body: &str) -> (f64, usize) {
    let state = s.world_state().unwrap();
    let body = &state.body(body).unwrap().body;
    (solidcraft_kernel::measure_mass(body).unwrap().volume, body.face_count())
}

/// `test` as tests run, always certified, and as the app runs it: with the design's own "Certify
/// geometry", off unless it is switched on.
fn both_ways(test: impl Fn()) {
    test();
    solidcraft_kernel::rigor::following_designs(test);
}

/// An Offset copy at distance 0 picked on the round, a quarter of the way round. It was lost, with
/// a message to pick the face again, and the part no longer followed its height.
///
/// Test change: main wants nothing said on opening, the saved volume again and one face a round. The saved
/// round has a crease of 0.0017 rad where it closes: its two end arcs meet at their ends and stand 0.0024
/// apart between them, which leaves 0.0033 mm2 of the body open. Its volume then hangs on the point it is
/// measured about (62991.98 to 62992.06 for points of the body; main reads 62992.0819), so it is known
/// again by its four faces and by `opened`, which holds its volume to what was first shown. The saved
/// bodies are kept and that is said, and the rebuild is held to the exact shape. At the angle `a` from the rim's
/// vertex, in turns, the radius is `r = 1.405 + 0.4 min(a, 1 - a)`. In the plane through the axis there the
/// round takes what lies between the corner and a quarter circle of `r`, about the axis
/// `r^2 (R - r/2) - (pi r^2/4 (R - r) + r^3/3)` a radian. Summed over the turn and taken off `pi R^2 H` that
/// is 62992.0582 and 65578.5257. Its area is the quarter's, `r (pi/2 (R - r) + r)` a radian. (The radius
/// changes by 0.0018 per unit of length, which changes both by its square only.) The copy is all of the
/// round, in however many faces.
#[test]
fn a_copy_of_a_variable_round_saved_by_0_70_0_and_0_73_0_is_still_there_and_follows_the_height() {
    both_ways(copies_follow_the_height);
}

fn copies_follow_the_height() {
    // Each half of the turn runs through the same radii, evenly.
    let steps = 1000;
    let radius = |i: i32| 1.405 + 0.2 * (f64::from(i) + 0.5) / f64::from(steps);
    let round = 2.0 * PI * (0..steps).map(radius).map(|r| r * (PI / 2.0 * (RADIUS - r) + r)).sum::<f64>() / f64::from(steps);
    for file in ["variable-round-copied-0.70.0.sc", "variable-round-copied-0.73.0.sc"] {
        let mut s = opened(file);
        assert_eq!(part(&mut s, "Part").1, 4, "{file}: the saved body, its round one face");
        rebuilt_at_both_heights(&mut s, [62992.0582, 65578.5257], file, |s, height| {
            let copy = s.world_state().unwrap().body("Copy").unwrap().body.clone();
            let copied: f64 = (0..copy.face_count()).map(|f| copy.face_area(f).unwrap().unwrap()).sum();
            assert!((copied - round).abs() < 1e-5 * round, "{file}, {height} high: {copied} of {round}");
        });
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
///
/// Test change: main wants nothing said on opening and the saved volume again. The chamfer of 0.5 runs
/// from the top's straight edge along the round's arc and down the side, where the wall and the cylinder
/// meet at 83.6 degrees. 0.73.0 set it back 0.563 and 0.567 there, to the feet of a ball of 0.5, and took 0.35 mm3
/// too much: a chamfer is set back its distance along each face (decision 99). So the saved body is kept,
/// that is said, and the rebuild is held to the exact shape. The round alone leaves 62992.0582 at
/// 15.37 high (the test above). The notch (x from -4 to 4, y from 30, z from 5) takes the integral over its
/// plan of `H - 5` less the round's drop, 500.3757. The chamfer takes, in each plane square to its edge,
/// what lies between the wall, the chord of its two feet and the part's surface: 0.5556 along the top,
/// 0.2546 round the arc and 1.1070 down the side, 1.9172. That leaves 62489.7653, and 65045.5309 at 16 high.
#[test]
fn a_notch_through_a_variable_round_saved_by_0_73_0_follows_the_height() {
    both_ways(notch_follows_the_height);
}

fn notch_follows_the_height() {
    let exact = [62489.7653, 65045.5309];
    let mut s = opened("variable-round-notched-0.73.0.sc");
    let saved = part_volume(&mut s);
    assert!(exact[0] - saved > 0.3, "the saved chamfer is too wide: {saved}");
    rebuilt_at_both_heights(&mut s, exact, "notched", |_, _| ());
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
