use super::*;
use solidcraft_derive::json;

/// How many faces of the design are cylinders, and its volume.
fn bends(s: &mut Session) -> (usize, f64) {
    let cylinders = run(s, "model.select", json!({"kind": "face", "type": "cylinder"}))["matches"].as_array().map_or(0, Vec::len);
    let m = run(s, "inspect.measure", json!({}));
    (cylinders, m["bodies"][0]["volume_mm3"].as_f64().unwrap())
}

/// `offset-face-bend-spline-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// an 80 x 50 sheet with one bent flange, its end face moved 1 mm in. The kernel extends the bend
/// as it moves the face, and the bend's two cylinders came out as splines. The section stays the
/// same over the length, so the volume is 79 / 80 of what it was. Opened, it is shown as saved and
/// said to come out differently; undo shows the rebuild, with its two cylinders.
#[test]
fn a_bend_beside_a_moved_face_is_a_cylinder_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-bend-spline-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (cylinders, saved) = bends(&mut s);
    assert_eq!(cylinders, 0, "as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(bends(&mut s).0, 0, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let (cylinders, rebuilt) = bends(&mut s);
    assert_eq!(cylinders, 2, "rebuilt");
    assert!((rebuilt - saved).abs() < 1e-6 * saved, "{rebuilt}, not {saved}");
    let whole = saved * 80.0 / 79.0;
    for d in [-1.0, -0.1, 0.5, 2.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40.0, 0, 2.5]], "height": 15}));
        run(&mut s, "solid.offset_face", json!({"distance": d, "faces": [[80, 25.0, 1.25]]}));
        let (cylinders, volume) = bends(&mut s);
        assert_eq!(cylinders, 2, "moved {d}");
        let want = whole * (80.0 + d) / 80.0;
        assert!((volume - want).abs() < 1e-6 * want, "moved {d}: {volume}, not {want}");
    }
}
