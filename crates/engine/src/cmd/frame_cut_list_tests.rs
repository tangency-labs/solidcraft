use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// One Frame Member of a 100 × 100 × 5 square tube (square corners) along the 3D polyline `points`, mitred at
/// each corner, in a sketch of its own named `name`.
fn frame(s: &mut Session, name: &str, points: &[[f64; 3]]) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.line3d", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
    let shs = json!({"kind": "rect_tube", "width": 100, "height": 100, "wall": 5, "outer_radius": 0});
    run(s, "frame.member", json!({"sketch": name, "profile": shs, "corner": "mitre"}));
}

fn near(v: &Value, want: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - want).abs() < 1e-3)
}

/// The portal frame of the cut-list RFC (#3820, #4003): span 10000, eaves at 4000, 10° rafters, mitred at the
/// eaves and the ridge. By hand: rafters 5000 / cos 10° = 5077.133 through the middle, + 50 (tan 40° + tan 10°) =
/// 5127.904 to cut, ends at 10° and 40°, both leaning in the frame's plane the same way (twist 0); columns 4000 +
/// 50 tan 40° = 4041.955, square and 40°.
#[test]
fn a_portal_frame_is_two_rows_of_two_with_their_cuts() {
    let mut s = Session::default();
    let ridge = 4000.0 + 5000.0 * 10f64.to_radians().tan();
    frame(&mut s, "Portal", &[[0.0, 0.0, 0.0], [0.0, 0.0, 4000.0], [5000.0, 0.0, ridge], [10000.0, 0.0, 4000.0], [10000.0, 0.0, 0.0]]);
    let r = run(&mut s, "frame.cut_list", json!({}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!((rows.len(), &r["total_pieces"], &r["left_out"]), (2, &json!(4), &json!([])), "{r}");
    for (row, item, length, angles, twist) in [(&rows[0], 1, 5127.904, [10.0, 40.0], json!(0.0)), (&rows[1], 2, 4041.955, [0.0, 40.0], Value::Null)] {
        assert_eq!((&row["item"], &row["count"], &row["profile"]), (&json!(item), &json!(2), &json!("Rect Tube 100x100x5")), "{row}");
        assert!(near(&row["length"], length), "{row}");
        assert!(near(&row["ends"][0]["angle"], angles[0]) && near(&row["ends"][1]["angle"], angles[1]), "{row}");
        assert_eq!((row.get("twist").cloned().unwrap_or(Value::Null), row.get("hand")), (twist, None), "{row}");
    }
}

/// A turned path (#4003) and its mirror image: three members of 900 on their lines, mitred, the second corner
/// turning up, so each middle piece is 900 + 2 × 50 = 1000 to cut, 45°/45°, its second cut turned 90° about its
/// axis, one way in the path and the other way in its mirror image: same length and cuts, but the saw cuts them as
/// two rows, a left and a right.
#[test]
fn a_piece_and_its_mirror_image_are_a_left_and_a_right_row() {
    let mut s = Session::default();
    frame(&mut s, "Turned", &[[0.0, 900.0, 0.0], [0.0, 0.0, 0.0], [900.0, 0.0, 0.0], [900.0, 0.0, 900.0]]);
    frame(&mut s, "Mirrored", &[[0.0, 900.0, 2000.0], [0.0, 0.0, 2000.0], [-900.0, 0.0, 2000.0], [-900.0, 0.0, 2900.0]]);
    let r = run(&mut s, "frame.cut_list", json!({}));
    let middles: Vec<&Value> = r["rows"].as_array().unwrap().iter().filter(|r| r["twist"].is_number()).collect();
    assert_eq!(middles.len(), 2, "{r}");
    let mut hands: Vec<&str> = middles.iter().map(|r| r["hand"].as_str().unwrap()).collect();
    hands.sort_unstable();
    assert_eq!(hands, ["L", "R"], "{r}");
    for m in middles {
        assert_eq!(m["count"], 1, "{m}");
        assert!(near(&m["length"], 1000.0), "{m}");
        assert!((m["twist"].as_f64().unwrap().abs() - 90.0).abs() < 1e-3, "{m}");
        assert_eq!(m["ends"], json!([{"cut": "angle", "angle": 45.0}, {"cut": "angle", "angle": 45.0}]), "{m}");
    }
}
