//! The replies of Break and Trim name the features that a cut leaves on one piece of the line
//! (#42978, #43215), and say nothing where none is.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// Each `(id, from, to)` a line, in a new finished sketch `name` on XY.
fn lines(s: &mut Session, name: &str, lines: &[(&str, [f64; 2], [f64; 2])]) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    for (id, from, to) in lines {
        run(s, "sketch.line", json!({"points": [from, to], "ids": [id]}));
    }
    run(s, "sketch.finish", json!({}));
}

/// Two uprights 300 mm long, `p1` and `p2`, 200 mm apart.
fn uprights(s: &mut Session, name: &str) {
    lines(s, name, &[("p1", [0.0, 0.0], [0.0, 300.0]), ("p2", [200.0, 0.0], [200.0, 300.0])]);
}

/// A Frame Member `name` of channels on `sketch`, its bodies named after `body`; `more` adds keys.
fn frame(s: &mut Session, sketch: &str, name: &str, body: &str, more: Value) {
    let mut p =
        json!({"sketch": sketch, "profile": {"kind": "channel", "width": 30, "height": 60, "web": 5, "flange": 6}, "name": name, "body_name": body});
    for (key, value) in more.as_object().unwrap() {
        p[key.as_str()] = value.clone();
    }
    run(s, "frame.member", p);
}

/// A rectangle of 100 x 60 with its right side `r`, in a finished sketch.
fn rectangle(s: &mut Session, name: &str) {
    let corners = [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]];
    lines(s, name, &[("b", corners[0], corners[1]), ("r", corners[1], corners[2]), ("t", corners[2], corners[3]), ("l", corners[3], corners[0])]);
}

/// A session with a sheet metal rule, 2 mm thick and with bends of 2 mm.
fn sheet_session() -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Plate2", "thickness": 2, "bend_radius": 2, "active": true}));
    s
}

/// The 100 x 60 rectangle as a sheet `Sheet`, from the sketch `Outline`.
fn sheet() -> Session {
    let mut s = sheet_session();
    rectangle(&mut s, "Outline");
    run(&mut s, "sheet.flange", json!({"sketch": "Outline", "name": "Base", "body_name": "Sheet"}));
    s
}

/// The reply's warnings; the key is left out where there is none.
fn warnings(reply: &Value) -> Vec<String> {
    let Some(said) = reply.get("warnings") else { return Vec::new() };
    let said: Vec<String> = said.as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    assert!(!said.is_empty(), "{reply}");
    said
}

/// The one curve a Break or Trim added.
fn added(reply: &Value) -> String {
    let curves = reply["created"]["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 1, "{reply}");
    curves[0].as_str().unwrap().to_string()
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// #42978: a listed line's member ends at the cut and nothing stands on the rest; where the frame
/// takes every line, the rest gets a new member, without the turn of the line's own.
#[test]
fn a_break_names_the_frame_member_that_keeps_one_piece() {
    let mut s = Session::default();
    uprights(&mut s, "Listed");
    frame(&mut s, "Listed", "Post frame", "Post", json!({"turns": {"p2": 180}, "lines": ["p1", "p2"]}));
    uprights(&mut s, "All");
    frame(&mut s, "All", "Column frame", "Column", json!({"turns": {"p2": 180}}));

    let reply = run(&mut s, "sketch.break", json!({"sketch": "Listed", "curve": "p2", "points": [[200, 200]]}));
    let new = added(&reply);
    let want = format!("Frame Member `Post frame`: `Post (2)` stands only on `p2`, now 200 mm long (was 300 mm); it has no member on `{new}`");
    assert_eq!(warnings(&reply), [want]);
    assert_eq!(body_names(&s), ["Post", "Post (2)", "Column", "Column (2)"]);

    let reply = run(&mut s, "sketch.break", json!({"sketch": "All", "curve": "p2", "points": [[200, 200]]}));
    let new = added(&reply);
    let want = format!(
        "Frame Member `Column frame`: `Column (2)` stands only on `p2`, now 200 mm long (was 300 mm); a new member stands on `{new}`, without the turn of `Column (2)`"
    );
    assert_eq!(warnings(&reply), [want]);
    assert_eq!(body_names(&s).len(), 5, "the new member: {:?}", body_names(&s));

    // A line whose member has no turn: only the new member is said. Two cuts make two pieces.
    let reply = run(&mut s, "sketch.break", json!({"sketch": "All", "curve": "p1", "points": [[0, 100], [0, 250]]}));
    let said = warnings(&reply);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("`Column` stands only on `p1`, now 100 mm long (was 300 mm); new members stand on `"), "{said:?}");
    assert!(!said[0].contains("turn"), "{said:?}");
}

/// A Trim in the middle of a line leaves a piece on each side of the gap; one at its end leaves one
/// piece, which is what was asked for. A stroke of Trim says the same, also as a dry run.
#[test]
fn a_trim_in_the_middle_names_the_frame_member_and_one_at_the_end_does_not() {
    let cut = || {
        let mut s = Session::default();
        lines(&mut s, "S", &[("p", [0.0, 0.0], [300.0, 0.0]), ("a", [100.0, -20.0], [100.0, 20.0]), ("b", [180.0, -20.0], [180.0, 20.0])]);
        frame(&mut s, "S", "Rail frame", "Rail", json!({"lines": ["p"]}));
        s
    };
    let want = |new: &str| format!("Frame Member `Rail frame`: `Rail` stands only on `p`, now 100 mm long (was 300 mm); it has no member on `{new}`");

    let mut s = cut();
    let reply = run(&mut s, "sketch.trim", json!({"sketch": "S", "curve": "p", "at": [140, 0]}));
    assert_eq!(warnings(&reply), [want(&added(&reply))]);

    let mut s = cut();
    let stroke = json!({"sketch": "S", "points": [[140, -5], [140, 5]]});
    let mut dry = stroke.clone();
    dry["dry_run"] = json!(true);
    let dry = run(&mut s, "sketch.trim.path", dry);
    let reply = run(&mut s, "sketch.trim.path", stroke);
    assert_eq!(warnings(&reply), [want(&added(&reply))]);
    assert_eq!(warnings(&dry), warnings(&reply));

    let mut s = cut();
    let reply = run(&mut s, "sketch.trim", json!({"sketch": "S", "curve": "p", "at": [250, 0]}));
    assert!(warnings(&reply).is_empty(), "{reply}");
}

/// #43215: an edge flange and a hem run along the piece that keeps the side's id, whether the sketch
/// is open or not when it is broken.
#[test]
fn a_break_names_the_flange_and_the_hem_on_a_side_of_a_sheet() {
    for (command, params) in [
        ("sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"})),
        ("sheet.hem", json!({"edges": [[100, 30, 0]], "length": 8, "name": "Lip"})),
    ] {
        for open in [false, true] {
            let mut s = sheet();
            run(&mut s, command, params.clone());
            if open {
                run(&mut s, "sketch.edit", json!({"sketch": "Outline"}));
            }
            let reply = run(&mut s, "sketch.break", json!({"sketch": "Outline", "curve": "r", "points": [[100, 40]]}));
            let want = format!("`Lip` stands only on the side drawn by `r`, now 40 mm long (was 60 mm); it does not run along `{}`", added(&reply));
            assert_eq!(warnings(&reply), [want], "{command}, open: {open}");
            if open {
                run(&mut s, "sketch.finish", json!({}));
            }
            let flat = run(&mut s, "sheet.flat_pattern", json!({"body": "Sheet"}));
            let bends = flat["bends"].as_array().unwrap();
            assert_eq!(bends.len(), 1, "{flat}");
            assert!((bends[0]["length"].as_f64().unwrap() - 40.0).abs() < 1e-6, "{command}, open: {open}: {}", bends[0]);
            // The other piece has no flange: a cut of it is nobody's.
            let other = added(&reply);
            let reply = run(&mut s, "sketch.break", json!({"sketch": "Outline", "curve": other, "points": [[100, 50]]}));
            assert!(warnings(&reply).is_empty(), "{reply}");
        }
    }
}

/// Nothing is said where every feature keeps what it had: a line without a member or flange, a
/// continuous frame, a suppressed one, a solid with a fillet, and a sheet recognized in a solid.
#[test]
fn a_break_that_changes_no_feature_says_nothing() {
    let quiet = |s: &mut Session, sketch: &str, curve: &str, at: Value| {
        let reply = run(s, "sketch.break", json!({"sketch": sketch, "curve": curve, "points": [at]}));
        assert!(warnings(&reply).is_empty(), "{sketch} {curve}: {reply}");
    };
    let mut s = Session::default();
    uprights(&mut s, "Listed");
    frame(&mut s, "Listed", "One", "One", json!({"lines": ["p1"]}));
    quiet(&mut s, "Listed", "p2", json!([200, 200]));
    uprights(&mut s, "Run");
    frame(&mut s, "Run", "Whole", "Whole", json!({"lines": ["p1"], "continuous": true}));
    quiet(&mut s, "Run", "p1", json!([0, 200]));
    uprights(&mut s, "Off");
    frame(&mut s, "Off", "Unused", "Unused", json!({"lines": ["p1"]}));
    run(&mut s, "timeline.suppress", json!({"feature": "Unused", "suppressed": true}));
    quiet(&mut s, "Off", "p1", json!([0, 200]));

    let mut s = sheet();
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    quiet(&mut s, "Outline", "l", json!([0, 40]));

    let mut s = sheet_session();
    rectangle(&mut s, "Block");
    run(&mut s, "solid.extrude", json!({"sketch": "Block", "distance": 10, "operation": "new", "body_name": "Solid"}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 30, 10]], "radius": 3}));
    quiet(&mut s, "Block", "r", json!([100, 40]));

    let mut s = sheet_session();
    rectangle(&mut s, "Plate");
    run(&mut s, "solid.extrude", json!({"sketch": "Plate", "distance": 2, "operation": "new", "body_name": "Sheet"}));
    run(&mut s, "sheet.recognize", json!({"body": "Sheet"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 0]], "height": 25, "name": "Lip"}));
    quiet(&mut s, "Plate", "r", json!([100, 40]));
}
