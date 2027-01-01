//! #44787: two set-back flanges whose bend reliefs cross cut the corner of the base off. The body
//! then holds a loose piece, which the feature's warning says.

use super::*;
use solidcraft_derive::json;

/// A 90 x 50 x 1.5 mm base, bend radius 1.5, reliefs 1 deep, with a flange along y = 0 set back
/// `setback` from its ends.
fn one_flange(setback: f64) -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "R", "thickness": 1.5, "bend_radius": 1.5, "k_factor": 0.44, "gap": 1.5, "relief_depth": 1, "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [90, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({}));
    run(&mut s, "sheet.flange", flange([45.0, 0.0], setback));
    s
}

fn flange(at: [f64; 2], setback: f64) -> Value {
    json!({"edges": [[at[0], at[1], 1.5]], "height": 14, "position": "inside", "height_from": "outer",
           "start_setback": setback, "end_setback": setback})
}

fn bodies(s: &mut Session) -> Value {
    run(s, "inspect.measure", json!({}))["bodies"].clone()
}

/// The flange along x = 90 beside the one along y = 0: the warning its step gives.
fn second(setback: f64) -> (Session, String) {
    let mut s = one_flange(setback);
    let reply = run(&mut s, "sheet.flange", flange([90.0, 25.0], setback));
    let warning = reply["warning"].as_str().unwrap_or_default().to_string();
    (s, warning)
}

#[test]
fn a_corner_cut_off_by_crossing_reliefs_is_said() {
    for setback in [2.0, 3.0, 4.0] {
        let (mut s, warning) = second(setback);
        assert!(warning.contains("loose"), "set back {setback}: {warning:?} {}", bodies(&mut s));
        assert!(warning.contains("set-back"), "{warning}");
        println!("{setback}: {warning}");
    }
}

#[test]
fn a_corner_left_on_the_base_says_nothing() {
    for setback in [0.0, 12.0] {
        let (mut s, warning) = second(setback);
        assert!(!warning.contains("loose"), "set back {setback}: {warning:?} {}", bodies(&mut s));
    }
}

/// A hole in the base, far from the corner, leaves the warning as it is.
#[test]
fn a_cut_elsewhere_on_the_sheet_does_not_hide_the_loose_corner() {
    let mut s = one_flange(3.0);
    run(&mut s, "solid.box", json!({"corner": [30, 20, -5], "length": 10, "width": 10, "height": 20, "operation": "cut"}));
    let reply = run(&mut s, "sheet.flange", flange([90.0, 25.0], 3.0));
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("loose"), "{warning:?} {}", bodies(&mut s));
}

/// With reliefs 1 deep and a 1.5 bend radius, the two meet at a point at a set-back of 5.5.
#[test]
fn reliefs_that_meet_at_a_point_are_refused_in_words() {
    let mut s = one_flange(5.5);
    let before = bodies(&mut s);
    let refused = s.execute("sheet.flange", &flange([90.0, 25.0], 5.5)).unwrap_err().to_string();
    assert!(refused.contains("bend reliefs") && refused.contains("set-back"), "{refused}");
    assert_eq!(bodies(&mut s), before);
}
