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
        let mut s = end_moved(d);
        let (cylinders, volume) = bends(&mut s);
        assert_eq!(cylinders, 2, "moved {d}");
        let want = whole * (80.0 + d) / 80.0;
        assert!((volume - want).abs() < 1e-6 * want, "moved {d}: {volume}, not {want}");
    }
}

/// An 80 x 50 x 2.5 sheet with one flange, its end face at x = 80 moved by `d`.
fn end_moved(d: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40.0, 0, 2.5]], "height": 15}));
    run(&mut s, "solid.offset_face", json!({"distance": d, "faces": [[80, 25.0, 1.25]]}));
    s
}

/// What a round of `radius` takes off all edges of the end of a sheet `thickness` thick with the
/// section `area`: (1 - pi / 4) r2 along each edge. The section is a strip, bent or not `area /
/// thickness` long along its middle, so its outline is twice that and twice the thickness.
fn rounded_end(area: f64, thickness: f64, radius: f64) -> f64 {
    (1.0 - std::f64::consts::FRAC_PI_4) * radius * radius * 2.0 * (area / thickness + thickness)
}

/// `offset-face-bend-end-again-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// the end of a bent sheet moved 1 mm in, the same end moved 1.5 mm out, and all its edges rounded
/// by 0.4 mm. The later steps picked the end as one face, across the bend. Computed again, the end
/// is still one face, so both steps find it.
#[test]
fn later_steps_on_the_moved_end_of_a_bent_sheet_still_find_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-bend-end-again-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (_, saved) = bends(&mut s);
    run(&mut s, "timeline.compute_all", json!({}));
    let (cylinders, rebuilt) = bends(&mut s);
    assert!(cylinders >= 2, "the bend is round again: {cylinders}");
    assert!((rebuilt - saved).abs() < 1e-5 * saved, "{rebuilt}, not {saved}");
}

/// All edges of the moved end round, whichever way it moved, as they did while the bend was a spline.
#[test]
fn the_edges_of_the_moved_end_of_a_bent_sheet_round() {
    for d in [-1.0, -0.3, 1.0] {
        let mut s = end_moved(d);
        let (_, plain) = bends(&mut s);
        run(&mut s, "solid.fillet", json!({"faces": [[80.0 + d, 25.0, 1.25]], "radius": 0.4}));
        let (_, rounded) = bends(&mut s);
        let want = rounded_end(plain / (80.0 + d), 2.5, 0.4);
        assert!((plain - rounded - want).abs() < 0.05 * want, "moved {d}: the rounds take {}, not {want}", plain - rounded);
    }
}
