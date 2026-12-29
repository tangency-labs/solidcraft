//! Two choices a step saves so that designs from before them keep their shape: what a tilt does at the
//! plate its block stands on (behaviour decision 248), and which side a closed sheet thickens to (249).
use super::*;
use solidcraft_derive::json;

/// `made`'s design as a build from before the change `pending` saved it: no feature has `field`.
fn saved_before(made: &Session, field: &str, pending: &str) -> Session {
    let mut file: Value = serde_json::from_str(&made.doc.to_json()).unwrap();
    for f in file["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove(field);
    }
    let changes = file["format_pending"].as_array_mut().unwrap();
    let all = changes.len();
    changes.retain(|n| n != pending);
    assert_eq!(changes.len() + 1, all, "the format has the change {pending}");
    Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap())
}

fn step(s: &Session, name: &str) -> Value {
    serde_json::to_value(s.doc.find_feature(name).unwrap()).unwrap()
}

/// A plate 40 x 40 x 5 with a block 10 x 10 x 10 on its middle, whose top is tilted by `turn`.
fn tilted(turn: Value, at_plate: Option<&str>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 5, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [15, 15, 5], "length": 10, "width": 10, "height": 10, "operation": "join", "targets": ["P"]}));
    let mut p = json!({"body": "P", "face": [20, 20, 15], "name": "Tilt"});
    p.as_object_mut().unwrap().extend(turn.as_object().unwrap().clone());
    if let Some(word) = at_plate {
        p["at_plate"] = json!(word);
    }
    run(&mut s, "solid.transform_face", p);
    s
}

const PLATE: f64 = 40.0 * 40.0 * 5.0;

/// About its edge at x = 15, 50 degrees down: at x = 25 the top would be 10 tan 50 = 11.9 lower, 1.9 below
/// the plate. Cut in, the block and what the slope takes out of the plate are together the integral of
/// 10 - t tan 50 over the 10 x 10 foot. Stopped, a wedge 10 high and 10 / tan 50 long is left on a whole plate.
fn about_its_edge() -> (Value, f64, f64) {
    let slope = 50f64.to_radians().det_tan();
    let turn = json!({"axis": "Y", "origin": [15, 20, 15], "angle": "50 deg"});
    (turn, PLATE + 10.0 * (100.0 - 50.0 * slope), PLATE + 10.0 * (10.0 * 10.0 / slope) / 2.0)
}

/// About a level line over the top's middle, askew to its sides, 60 degrees: only one corner of the foot goes
/// below the plate. Cut in, the mean height over the foot stays 10. Stopped, the corner's part below the plate
/// is not taken: with d what the corner, 5 sqrt 2 from the axis, is past the line where the top meets the
/// plate, that is the integral of 2 t tan 60 (d - t) from 0 to d.
fn about_its_middle() -> (Value, f64, f64) {
    let slope = 60f64.to_radians().det_tan();
    let d = 50f64.sqrt() - 10.0 / slope;
    let turn = json!({"axis": [1, -1, 0], "origin": [20, 20, 15], "angle": "60 deg"});
    (turn, PLATE + 1000.0, PLATE + 1000.0 + slope * d * d * d / 3.0)
}

/// Decision 248 (scx PF11756, D199): a new Transform Face cuts into the plate, saves that, and stops at
/// the plate where asked.
#[test]
fn a_tilt_below_the_plate_cuts_in_or_stops_as_asked() {
    for (turn, cut_in, stopped) in [about_its_edge(), about_its_middle()] {
        for (word, saved, want) in [(None, "cut_in", cut_in), (Some("cut_in"), "cut_in", cut_in), (Some("stop"), "stop", stopped)] {
            let mut s = tilted(turn.clone(), word);
            assert_eq!(step(&s, "Tilt")["at_plate"], json!(saved));
            assert!((volume(&mut s) - want).abs() < 1e-6, "{turn} {word:?}: {} not {want}", volume(&mut s));
        }
    }
}

/// Decision 248: a step saved before the choice keeps the shape it had. Tilted over its middle it stopped
/// at the plate. It saves no choice, through an edit too, until one is picked.
#[test]
fn a_saved_tilt_without_a_choice_keeps_its_shape_until_one_is_picked() {
    let (turn, cut_in, stopped) = about_its_middle();
    let mut s = saved_before(&tilted(turn, None), "at_plate", "transform-face-at-plate");
    assert!((volume(&mut s) - stopped).abs() < 1e-6, "{} not {stopped}", volume(&mut s));
    // (a move of its own along with the turn, and back)
    for up in ["1 mm", "0 mm"] {
        run(&mut s, "timeline.edit", json!({"feature": "Tilt", "set": {"translate": ["0", "0", up]}}));
    }
    assert_eq!(step(&s, "Tilt").get("at_plate"), None, "nobody chose");
    assert!((volume(&mut s) - stopped).abs() < 1e-6, "edited: {}", volume(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Tilt", "set": {"at_plate": "cut_in"}}));
    assert_eq!(step(&s, "Tilt")["at_plate"], json!("cut_in"));
    assert!((volume(&mut s) - cut_in).abs() < 1e-6, "picked: {} not {cut_in}", volume(&mut s));
}

/// A closed sheet, the tube of [`walls`], `turned` over or not, thickened by 2.
fn thickened_tube(turned: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Ring"}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.sweep", json!({"sketch": "Ring", "curves": ["c1"], "path_sketch": "Path", "path": ["c1"], "body_name": "Torus"}));
    if turned {
        run(&mut s, "surface.reverse_normal", json!({"body": "Torus"}));
    }
    assert!(s.model.state().body("Torus").unwrap().is_closed_sheet());
    run(&mut s, "surface.thicken", json!({"bodies": ["Torus"], "thickness": 2, "operation": "new_body", "body_name": "Wall", "name": "Wall"}));
    s
}

/// The wall round a tube of radius 5 on a circle of radius 40, 2 thick outside it and inside it, by Pappus.
fn walls() -> [f64; 2] {
    let ring = |outer: f64, inner: f64| 2.0 * PI * PI * 40.0 * (outer * outer - inner * inner);
    [ring(7.0, 5.0), ring(5.0, 3.0)]
}

fn wall(s: &Session) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body("Wall").unwrap().body).unwrap().volume
}

/// Decision 249 (scx PF11450, D196): a closed sheet thickens to its outside, also after Reverse Normal. A
/// step saved before keeps the side its faces look to, through an edit too. A swept tube's look in (as swept
/// round 52's build grew it to 12633.09 mm^3, turned over to 18949.64), and its sheet records no inside.
#[test]
fn a_closed_sheet_thickens_outward_and_a_saved_one_keeps_its_side() {
    let [outside, inside] = walls();
    for (turned, before) in [(false, inside), (true, outside)] {
        let s = thickened_tube(turned);
        assert!(rel(wall(&s), outside) < 1e-6, "new, turned {turned}: {} not {outside}", wall(&s));
        assert_eq!(step(&s, "Wall")["closed_outside"], json!(true));
        let mut old = saved_before(&s, "closed_outside", "thicken-closed-sheet-outside");
        assert!(rel(wall(&old), before) < 1e-6, "saved, turned {turned}: {} not {before}", wall(&old));
        run(&mut old, "timeline.edit", json!({"feature": "Wall", "set": {"thickness": "2 mm"}}));
        assert_eq!(step(&old, "Wall").get("closed_outside"), None);
        assert!(rel(wall(&old), before) < 1e-6, "edited, turned {turned}: {} not {before}", wall(&old));
    }
}
