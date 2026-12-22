//! A piece far smaller than the face it is cut from (#24284), in designs an older version saved.

use super::*;

/// The design in `src/tests/fixtures/<name>`, opened as a window opens it, with what its recheck
/// says and this build's bodies shown (a body that came out differently is first shown as saved,
/// and Undo gives the one built here).
fn opened_and_rebuilt(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    if said.contains("came out differently") {
        run(&mut s, "edit.undo", json!({}));
    }
    s
}

fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.clone()).collect()
}

/// `surface-trim-small-corner-refused-0.69.2.sc`, saved by SolidCraft 0.69.2: a sheet 18 x 10 and a
/// Trim by a plane 15 deg to its left edge that meets it `h` = 0.1 below the top. 0.69.2 refused
/// the Trim ("no line interval classifies into the face") and saved the sheet untrimmed, 180.
/// Opened here the Trim builds: 180 less the triangle of legs 0.1 and 0.1 tan 15 deg, and `h` = 1
/// takes one of legs 1 and tan 15 deg.
#[test]
fn a_small_corner_trim_refused_by_0_69_2_builds_on_open() {
    let mut s = opened_and_rebuilt("surface-trim-small-corner-refused-0.69.2.sc");
    let tan15 = 2.0 - 3f64.sqrt();
    for h in [0.1, 1.0, 0.1] {
        run(&mut s, "parameters.change", json!({"name": "h", "expression": format!("{h}")}));
        assert_eq!(errors(&s), Vec::<String>::new());
        let area = run(&mut s, "inspect.measure", json!({}))["total"]["area_mm2"].as_f64().unwrap();
        let want = 180.0 - h * h * tan15 / 2.0;
        assert!((area - want).abs() < 1e-8, "h {h}: {area} vs {want}");
    }
}

/// `split-face-small-corner-raised-0.69.2.sc`, saved by SolidCraft 0.69.2: a box 18 x 10 x 10, its
/// top split 0.1 from the corner (18, 0) by an upright plane at 45 deg (Split), the small piece
/// raised 1 (Raise) and the rest 0.5 (Raise Rest). 0.69.2 found no point inside the small piece,
/// so it named the pieces by the faces around them, and the raises refer to `F1:+z` and
/// `F1:+z#[F1:+y,F1:-x]`. Here the pieces are named by the side of the plane they lie on, as every
/// larger piece was, and both raises still find theirs: 1800 + 0.005 · 1 + 179.995 · 0.5.
#[test]
fn raised_pieces_of_a_small_split_saved_by_0_69_2_find_their_faces() {
    let mut s = opened_and_rebuilt("split-face-small-corner-raised-0.69.2.sc");
    let want = 1800.0 + 0.005 + 179.995 * 0.5;
    assert_eq!(errors(&s), Vec::<String>::new());
    assert!((volume(&mut s) - want).abs() < 1e-8, "opened: {}", volume(&mut s));
    // built from the design alone
    let mut again = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap());
    assert_eq!(errors(&again), Vec::<String>::new());
    assert!((volume(&mut again) - want).abs() < 1e-8, "rebuilt: {}", volume(&mut again));
    run(&mut again, "timeline.roll_to", json!({"position": 2}));
    let faces = run(&mut again, "model.faces", json!({"body": "B"}));
    let mut tops: Vec<&str> =
        faces["faces"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).filter(|n| n.starts_with("F1:+z")).collect();
    tops.sort_unstable();
    assert_eq!(tops, ["F1:+z#[F2:split:+]", "F1:+z#[F2:split:-]"]);
}
