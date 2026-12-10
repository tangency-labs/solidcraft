use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// One Frame Member along the 3D polyline `points`, in a sketch of its own named `name`: `member` is the rest of
/// `frame.member`'s parameters.
fn member(s: &mut Session, name: &str, points: &[[f64; 3]], member: Value) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, "sketch.line3d", json!({"points": points}));
    run(s, "sketch.finish", json!({}));
    let mut p = member;
    p["sketch"] = json!(name);
    run(s, "frame.member", p);
}

/// One Frame Member of a 100 × 100 × 5 square tube (square corners) along the 3D polyline `points`, mitred at
/// each corner, in a sketch of its own named `name`.
fn frame(s: &mut Session, name: &str, points: &[[f64; 3]]) {
    let shs = json!({"kind": "rect_tube", "width": 100, "height": 100, "wall": 5, "outer_radius": 0});
    member(s, name, points, json!({"profile": shs, "corner": "mitre"}));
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
/// axis, one way in the path and the other way in its mirror image: same length and cuts (each across a face of the
/// square, lean 0 up to a quarter turn), but the saw cuts them as two rows, a left and a right.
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
        assert_eq!(m["ends"], json!([{"cut": "angle", "angle": 45.0, "lean": 0.0}, {"cut": "angle", "angle": 45.0, "lean": 0.0}]), "{m}");
    }
}

/// A 10 × 10 bar of 100 on its line, its end trimmed to the plane x + z = 150 and its start extended to x = −20
/// (the slanted-end trim of `frame_tests`): by hand 155 − (−20) = 175 to cut, square at the start and 45° at the
/// end, as the trim cut it, not square as the member left it.
#[test]
fn a_trimmed_end_is_listed_as_the_trim_cut_it() {
    let mut s = Session::default();
    member(
        &mut s,
        "BarLine",
        &[[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]],
        json!({"profile": {"kind": "bar", "width": 10, "height": 10}, "body_name": "Bar"}),
    );
    run(&mut s, "frame.trim", json!({"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 1]}}}));
    run(&mut s, "frame.trim", json!({"members": ["Bar"], "to": {"plane": {"origin": [-20, 0, 0], "normal": [1, 0, 0]}}, "end": "start"}));
    let r = run(&mut s, "frame.cut_list", json!({}));
    let row = &r["rows"][0];
    assert_eq!((&r["total_pieces"], &r["left_out"]), (&json!(1), &json!([])), "{r}");
    assert!(near(&row["length"], 175.0), "{row}");
    assert_eq!((&row["ends"][0]["angle"], &row["ends"][1]["cut"], &row["ends"][1]["angle"]), (&json!(0.0), &json!("angle"), &json!(45.0)), "{row}");
}

/// Two I-beams 200 × 100 × 6 of 1000, one with 8 flanges and one with 12: named alike, but two stocks, two rows.
#[test]
fn profiles_of_one_name_and_different_sizes_are_two_rows() {
    let mut s = Session::default();
    for (name, flange, y) in [("Light", 8, 0.0), ("Heavy", 12, 500.0)] {
        let beam = json!({"kind": "i_beam", "height": 200, "width": 100, "web": 6, "flange": flange});
        member(&mut s, name, &[[0.0, y, 0.0], [1000.0, y, 0.0]], json!({"profile": beam}));
    }
    let r = run(&mut s, "frame.cut_list", json!({}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{r}");
    for row in rows {
        assert_eq!((&row["profile"], &row["count"]), (&json!("I-Beam 200x100x6"), &json!(1)), "{row}");
    }
}

/// A rectangle of Ø 60 × 4 pipe, butted and coped: each short side is coped at both ends to the long sides. The
/// end records do not hold a cope's shape, so no two coped pieces share a row.
#[test]
fn coped_pieces_are_rows_of_one() {
    let mut s = Session::default();
    let pipe = json!({"kind": "round_tube", "diameter": 60, "wall": 4});
    let corners = [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [1000.0, 600.0, 0.0], [0.0, 600.0, 0.0], [0.0, 0.0, 0.0]];
    member(&mut s, "Rect", &corners, json!({"profile": pipe, "corner": "butt", "coped": true}));
    let r = run(&mut s, "frame.cut_list", json!({}));
    let rows = r["rows"].as_array().unwrap();
    let coped: Vec<&Value> = rows.iter().filter(|r| r["ends"].as_array().unwrap().iter().any(|e| e["cut"] == "coped")).collect();
    assert!(!coped.is_empty(), "{r}");
    assert!(coped.iter().all(|r| r["count"] == 1), "{r}");
}

/// A continuous member keeps no end records: its body is named under left_out, not dropped.
#[test]
fn a_member_with_no_end_records_is_left_out_by_name() {
    let mut s = Session::default();
    let shs = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    member(
        &mut s,
        "Post path",
        &[[0.0, 0.0, 0.0], [0.0, 0.0, 300.0]],
        json!({"lines": ["w1"], "continuous": true, "body_name": "Post", "profile": shs}),
    );
    let r = run(&mut s, "frame.cut_list", json!({}));
    assert_eq!((&r["rows"], &r["left_out"][0]["body"]), (&json!([]), &json!("Post")), "{r}");
}

/// Square-ended bars of 1000.0001 and 1000.0004: both 1000.000 to three places, one row, its length the one given.
#[test]
fn a_row_gives_the_length_its_pieces_were_grouped_by() {
    let mut s = Session::default();
    for (name, length, y) in [("A", 1000.0001, 0.0), ("B", 1000.0004, 100.0)] {
        member(&mut s, name, &[[0.0, y, 0.0], [length, y, 0.0]], json!({"profile": {"kind": "bar", "width": 10, "height": 10}}));
    }
    let r = run(&mut s, "frame.cut_list", json!({}));
    assert_eq!((r["rows"].as_array().unwrap().len(), &r["rows"][0]["count"], &r["rows"][0]["length"]), (1, &json!(2), &json!(1000.0)), "{r}");
}

/// Two 100 × 50 bars along X (100 across, along Y; 50 high), each cut at 45° to 1025 at its far point: one across
/// its height (x + z = 1000, z in ±25), one across its width (x + y = 975, y in ±50). Same length and angle, but
/// the cut crosses another face: two rows, leaning 90° and 0° from the profile's x (here Y), up to a half turn.
#[test]
fn a_cut_across_another_face_of_the_profile_is_another_row() {
    let mut s = Session::default();
    for (name, y, origin, normal) in [("High", 0.0, [1000, 0, 0], [1, 0, 1]), ("Wide", 500.0, [975, 500, 0], [1, 1, 0])] {
        member(&mut s, name, &[[0.0, y, 0.0], [900.0, y, 0.0]], json!({"profile": {"kind": "bar", "width": 100, "height": 50}, "body_name": name}));
        run(&mut s, "frame.trim", json!({"members": [name], "to": {"plane": {"origin": origin, "normal": normal}}}));
    }
    let r = run(&mut s, "frame.cut_list", json!({}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{r}");
    let mut leans: Vec<(f64, &Value)> = rows.iter().map(|row| (row["ends"][1]["lean"].as_f64().unwrap(), &row["length"])).collect();
    leans.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(leans, [(0.0, &json!(1025.0)), (90.0, &json!(1025.0))], "{r}");
}

/// A sketch id may hold `>`: an L of 40 square tube, lines `p` (0, 0)…(600, 0) and `p>q` (600, 0)…(600, 400), mitred.
/// `p>q` is a line of its own, not a piece of `p`: by hand 600 + 20 = 620 and 400 + 20 = 420, both listed.
#[test]
fn a_line_whose_id_holds_a_greater_than_sign_is_listed() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "L"}));
    for (id, points) in [("p", [[0, 0], [600, 0]]), ("p>q", [[600, 0], [600, 400]])] {
        run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let shs = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
    run(&mut s, "frame.member", json!({"sketch": "L", "profile": shs, "corner": "mitre"}));
    let r = run(&mut s, "frame.cut_list", json!({}));
    let lengths: Vec<f64> = r["rows"].as_array().unwrap().iter().map(|row| row["length"].as_f64().unwrap()).collect();
    assert_eq!((lengths, &r["left_out"]), (vec![620.0, 420.0], &json!([])), "{r}");
}

/// In an inch design with w = 1 in, a bar `w + 2` wide reads the 2 in inches, as the member is built: 3 in = 76.2
/// across and 27.4 mm high, not 27.4 square. Beside a 27.4 square bar of the same length: two stocks, two rows.
#[test]
fn a_profile_size_reads_its_bare_numbers_in_the_design_units() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "1 in"}));
    for (name, width, y) in [("Wide", "w + 2", 0.0), ("Square", "27.4 mm", 10.0)] {
        member(&mut s, name, &[[0.0, y, 0.0], [20.0, y, 0.0]], json!({"profile": {"kind": "bar", "width": width, "height": "27.4 mm"}}));
    }
    let r = run(&mut s, "frame.cut_list", json!({}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{r}");
    assert!(rows.iter().all(|row| row["count"] == 1) && rows[0]["profile"] != rows[1]["profile"], "{r}");
}

/// An L of Ø 60 × 4 pipe, butted and coped at the corner, each free end then trimmed square: the trim moves only the
/// free end, so the coped piece keeps its coped end.
#[test]
fn a_trim_at_one_end_keeps_the_cope_at_the_other() {
    let mut s = Session::default();
    let pipe = json!({"kind": "round_tube", "diameter": 60, "wall": 4});
    member(&mut s, "Ell", &[[0.0, 600.0, 0.0], [0.0, 0.0, 0.0], [1000.0, 0.0, 0.0]], json!({"profile": pipe, "corner": "butt", "coped": true}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    run(&mut s, "frame.trim", json!({"members": [names[0]], "to": {"plane": {"origin": [0, 500, 0], "normal": [0, 1, 0]}}, "end": "start"}));
    run(&mut s, "frame.trim", json!({"members": [names[1]], "to": {"plane": {"origin": [900, 0, 0], "normal": [1, 0, 0]}}, "end": "end"}));
    let r = run(&mut s, "frame.cut_list", json!({}));
    let coped = r["rows"].as_array().unwrap().iter().filter(|row| row["ends"].as_array().unwrap().iter().any(|e| e["cut"] == "coped")).count();
    assert_eq!((coped, &r["left_out"]), (1, &json!([])), "{r}");
}

/// The bar of `a_trimmed_end_is_listed_as_the_trim_cut_it`, saved and opened again from its saved model: by hand
/// still 175, square and 45°, so the opened model knows which ends the trims moved. A cache saved before it kept
/// that is evaluated again.
#[test]
fn a_trimmed_end_is_listed_alike_after_the_design_is_opened_again() {
    let mut s = Session::default();
    member(
        &mut s,
        "BarLine",
        &[[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]],
        json!({"profile": {"kind": "bar", "width": 10, "height": 10}, "body_name": "Bar"}),
    );
    run(&mut s, "frame.trim", json!({"members": ["Bar"], "to": {"plane": {"origin": [150, 0, 0], "normal": [1, 0, 1]}}}));
    run(&mut s, "frame.trim", json!({"members": ["Bar"], "to": {"plane": {"origin": [-20, 0, 0], "normal": [1, 0, 0]}}, "end": "start"}));
    let saved = s.model.saved(&s.doc).unwrap();
    assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok(), "the saved model is adopted, not evaluated again");
    let mut older = solidcraft_doc::SavedModel { records: saved.records.clone(), bodies: saved.bodies.clone() };
    for state in older.records["states"].as_array_mut().unwrap() {
        for member in state["frame_members"].as_array_mut().unwrap() {
            member.as_object_mut().unwrap().remove("trimmed");
        }
    }
    assert!(solidcraft_doc::Model::adopt(&s.doc, &older).is_err(), "a cache without trim flags is evaluated again");
    let mut opened = Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), Some(&saved));
    let r = run(&mut opened, "frame.cut_list", json!({}));
    let row = &r["rows"][0];
    assert_eq!((&r["total_pieces"], &r["left_out"]), (&json!(1), &json!([])), "{r}");
    assert!(near(&row["length"], 175.0), "{row}");
    assert_eq!((&row["ends"][0]["angle"], &row["ends"][1]["cut"], &row["ends"][1]["angle"]), (&json!(0.0), &json!("angle"), &json!(45.0)), "{row}");
}
